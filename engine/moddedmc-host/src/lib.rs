//! moddedMC-rust content host.
//!
//! Content mods are libraries in the server's `mods/` folder that speak the stable mod ABI
//! (see [`native`] and docs/MOD-ABI.md), so they need not come from the server's build.
//! The host owns the registry, keeps each placed block's identity and state as
//! custom data on a vanilla stand-in block entity (saved by Pumpkin with the
//! chunk), and delivers due block entities to each mod in one batch per tick.

mod actor_controls;
mod actor_leashes;
mod actor_prediction;
mod actor_tool_mining;
mod actor_visual;
#[cfg(feature = "perf-allocations")]
mod allocations;
mod anvil;
mod beam_wires;
mod block_displays;
mod block_entity_presentation;
mod block_output;
mod block_state_properties;
mod block_tooltips;
mod boat_physics;
mod brewing;
mod client_presentation;
mod companion;
mod connectionless_player;
mod console;
mod container_loot;
mod containers;
mod content;
mod content_doors;
mod content_ladders;
mod content_multipart;
mod content_pack;
mod content_panes;
mod content_scaffolding;
mod content_slab;
mod content_stairs;
mod content_trapdoors;
mod content_walls;
mod crafting;
mod custom_effects;
mod dimension_destinations;
mod display_spin;
mod distant_lod;
mod dragon_fight_drops;
mod effects;
mod enchantments;
mod energy_world;
mod entities;
mod equipment;
mod falling_blocks;
mod fluid_world;
mod interaction;
mod interfaces;
mod inventory_menu;
mod item_custody;
mod journaled_projectiles;
mod live_stats;
mod living_death;
mod living_knockback;
mod load_order;
mod loaded_volume;
mod loaded_worlds;
mod machine_fireworks;
mod menu_checkpoint;
mod merchant_screen;
mod mmc_archive;
mod mob_ai;
mod mob_presentation;
mod mobs;
mod mounted_native_dispensing;
mod native;
mod native_block_rules;
mod native_entity;
mod native_item_use;
mod native_minecarts;
mod native_mobs;
mod pack_item_filter;
mod pack_lock;
mod pack_screen;
mod placement_presentation;
mod player_actions;
mod player_damage;
mod player_death;
mod player_transactions;
mod private_container;
mod private_mesh;
mod projectile_world;
mod remote_view;
mod resources;
mod saved_chunk_snapshots;
mod saved_data;
mod scoreboard;
mod services;
mod spawner_ticks;
mod stack_interactions;
mod stacks;
mod stats;
mod structure_cells;
mod tags;
mod temporary_beds;
mod text_localization;
mod trade_compost;
mod visibility_tags;
mod world_lifecycle;
mod world_mesh;
mod world_mods;
mod world_points;
mod worldgen_biomes;
mod worldgen_block_entities;
mod worldgen_configured_features;
mod worldgen_environment;
mod worldgen_features;
mod worldgen_groups;
mod worldgen_lookup;
mod worldgen_piece_chests;
mod worldgen_procedural_structures;
mod worldgen_sampling;
mod worldgen_structure_replacements;
mod worn_armor;

use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, LazyLock, Mutex, MutexGuard, Once, OnceLock, PoisonError, RwLock, RwLockReadGuard,
        RwLockWriteGuard, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

use moddedmc_api::abi::{self, Str, code};
use native::{BlockArgs, Native};
use pumpkin_core::{
    entity::player::Player,
    net::ClientPlatform,
    plugin::{
        BoxFuture, Cancellable, EventPriority, EventRwHandler,
        api::events::{
            entity::{
                entity_damage::EntityDamageEvent,
                entity_damage_accepted::{EntityDamageAcceptedEvent, EntityDamageRejectedEvent},
                entity_damage_final::EntityDamageFinalEvent,
                entity_damage_observed::EntityDamageObservedEvent,
                entity_death::EntityDeathEvent,
                entity_potion_effect::EntityPotionEffectEvent,
            },
            player::{
                player_interact_entity_event::PlayerInteractEntityEvent,
                player_join::PlayerJoinEvent,
            },
        },
        block::block_break::BlockBreakEvent,
        dialog::dialog_click_action::DialogClickActionEvent,
        player::player_interact_event::PlayerInteractEvent,
        server::{server_command::ServerCommandEvent, server_tick_start::ServerTickStartEvent},
        world::world_save::WorldSaveEvent,
    },
    server::Server,
    world::World,
};
use pumpkin_data::{Block, item::Item, item_stack::ItemStack};
use pumpkin_inventory::Inventory;
use pumpkin_nbt::tag::NbtTag;
use pumpkin_protocol::{
    ConnectionState, IdOr,
    java::client::{
        config::CConfigShowDialog,
        dialog::{Dialog, DialogNBT},
        play::CPlayShowDialog,
    },
};
use pumpkin_util::{math::position::BlockPos, text::TextComponent};

/// Custom-data namespace used on block entities and item stacks.
pub const NAMESPACE: &str = "moddedmc";
/// Item custom-data key holding the block id the item places.
pub const ITEM_BLOCK_KEY: &str = "block";
const KEY_ID: &str = "id";
const KEY_VERSION: &str = "v";
const KEY_STATE: &str = "s";
/// Vanilla blocks with a block entity accepted as stand-ins.
const STAND_INS: [&str; 3] = ["barrel", "dropper", "dispenser"];
/// How often (ticks) loaded custom blocks are re-indexed, which also picks up reloaded chunks.
const DISCOVERY_INTERVAL: i32 = 20;
const MAX_STATE_BYTES: usize = 64 * 1024;

struct ContentMod {
    module: Native,
    package: Option<mmc_archive::PackageResources>,
    /// Registration has started, so it is never run twice.
    registered: bool,
    /// Registration committed; a failed mod stays listed so indices hold but gets no events.
    active: bool,
}

struct EntityType {
    id: String,
    mod_idx: usize,
    state_version: u32,
    initial_state: Vec<u8>,
    tick_interval: Option<u32>,
}

struct BlockType {
    id: String,
    display_name: String,
    stand_in: &'static Block,
    entity_type: usize,
}

#[derive(Default)]
struct Registry {
    entity_types: Vec<EntityType>,
    blocks: Vec<BlockType>,
}

impl Registry {
    fn block(&self, id: &str) -> Option<usize> {
        self.blocks.iter().position(|b| b.id == id)
    }
}

// Keep only one unambiguous, bounded observed rejected Content.add_block ID.
// A mod may handle a duplicate itself; never report it as a failed registration
// unless that module's register callback actually returns DUPLICATE_ID.
#[derive(Default)]
struct DuplicateContentBlock {
    observed: Option<String>,
    ambiguous: bool,
}

impl DuplicateContentBlock {
    fn reject(&mut self, id: &str) -> i32 {
        if id.len() > 120 || !valid_id(id) {
            self.ambiguous = true;
        } else if let Some(first) = self.observed.as_deref() {
            self.ambiguous |= first != id;
        } else if !self.ambiguous {
            self.observed = Some(id.to_owned());
        }
        code::DUPLICATE_ID
    }

    fn failed_id(&self, result: i32) -> Option<&str> {
        if result != code::DUPLICATE_ID || self.ambiguous {
            return None;
        }
        self.observed.as_deref()
    }
}

#[test]
fn duplicate_content_block_diagnostic_requires_one_exact_id_and_failed_registration() {
    let mut duplicate = DuplicateContentBlock::default();
    assert_eq!(duplicate.failed_id(code::DUPLICATE_ID), None);
    let id = "alexscaves:geothermal_vent";
    assert_eq!(duplicate.reject(id), code::DUPLICATE_ID);
    assert_eq!(duplicate.failed_id(code::DUPLICATE_ID), Some(id));
    assert_eq!(duplicate.failed_id(code::OK), None);
    assert_eq!(duplicate.failed_id(code::INVALID_DEFINITION), None);
    assert_eq!(duplicate.reject(id), code::DUPLICATE_ID);
    assert_eq!(duplicate.failed_id(code::DUPLICATE_ID), Some(id));
    assert_eq!(
        duplicate.reject("alexscaves:geothermal_vent_thin"),
        code::DUPLICATE_ID
    );
    assert_eq!(duplicate.failed_id(code::DUPLICATE_ID), None);

    let longest = format!("alexscaves:{}", "x".repeat(109));
    let mut bounded = DuplicateContentBlock::default();
    assert_eq!(longest.len(), 120);
    assert_eq!(bounded.reject(&longest), code::DUPLICATE_ID);
    assert_eq!(
        bounded.failed_id(code::DUPLICATE_ID),
        Some(longest.as_str())
    );

    for invalid in [
        "minecraft:stone".to_owned(),
        "alexscaves:bad id".to_owned(),
        format!("alexscaves:{}", "x".repeat(121)),
    ] {
        let mut refused = DuplicateContentBlock::default();
        assert_eq!(refused.reject(&invalid), code::DUPLICATE_ID);
        assert_eq!(refused.failed_id(code::DUPLICATE_ID), None);
        assert_eq!(refused.reject(id), code::DUPLICATE_ID);
        assert_eq!(refused.failed_id(code::DUPLICATE_ID), None);
    }
}

/// Definitions a mod adds during its `register` call, committed only if it succeeds.
pub struct Staging<'a> {
    registry: &'a Registry,
    package: Option<&'a mmc_archive::PackageResources>,
    mod_idx: usize,
    entity_types: Vec<EntityType>,
    blocks: Vec<BlockType>,
    /// (name, description, tag)
    commands: Vec<(String, String, u64)>,
    command_trees: Vec<interfaces::CommandTree>,
    on_stopping: Option<abi::StopCallback>,
    on_started: Option<abi::StopCallback>,
    on_player_join: Option<abi::PlayerJoinCallback>,
    on_config_reload: Option<abi::ConfigReloadCallback>,
    on_first_strike: Option<abi::FirstStrikeFn>,
    content: Vec<content::Registration>,
    duplicate_content_block: DuplicateContentBlock,
    content_index: std::collections::HashMap<String, usize>,
    content_items: Vec<content::ItemRegistration>,
    content_item_index: std::collections::HashMap<String, usize>,
    content_hooks: content::Hooks,
    state_cache: content::StateCache,
    mobs: Vec<mobs::Registration>,
    villager_work: Option<abi::VillagerWorkFn>,
    world_lifecycle: Option<abi::WorldLifecycleCallbacks>,
    mob_ai: std::collections::BTreeMap<String, mob_ai::TypeAi>,
    criterion_triggers: Vec<String>,
    custom_statistics: Vec<String>,
    advancement_completed: Option<abi::AdvancementCompletedFn>,
    target_veto: Option<abi::TargetVetoCallback>,
    saved_keys: Vec<(u64, String)>,
    player_death: Option<player_death::Callback>,
    player_death_with_kept_inventory: Option<abi::PlayerDeathWithKeptInventoryCallback>,
    player_damage: Option<player_damage::Veto>,
    living_knockback: Option<abi::LivingKnockbackFn>,
    living_knockback_source: Option<abi::LivingKnockbackWithSourceFn>,
    armor_fire_immunity: Option<worn_armor::Rule>,
    worn_fluid_motion: Option<abi::WornFluidMotionFn>,
    brewed_potion: Option<abi::BrewedPotionFn>,
    pre_actions: interaction::PreActions,
    projectile_impact: Option<abi::ProjectileImpactFn>,
    hurt_cooldown: Option<abi::HurtCooldownFn>,
    inventory_menu: inventory_menu::Registration,
    native_actor: Option<native_entity::Registration>,
    native_minecarts: Vec<native_minecarts::Registration>,
    native_cart_cargo: Option<native_minecarts::cargo::Registration>,
    private_container: Option<private_container::Registration>,
    services: Vec<services::Registration>,
    player_actions: Vec<player_actions::Registration>,
    equipment: Vec<(String, equipment::Hook)>,
    item_destroyed: Option<abi::ItemDestroyedFn>,
    item_loss: Option<abi::ItemLossFn>,
    item_void: Option<abi::GroundVoidFn>,
    item_tick_below: Option<stacks::ItemTickBelow>,
    item_explosion_immunity: Option<abi::ItemExplosionImmunityFn>,
    item_pickup: Option<player_transactions::PickupHook>,
    block_pick: Option<abi::BlockPickFn>,
    journaled_block_pick: Option<abi::JournaledBlockPickFn>,
    disabled_structure_sets: Vec<String>,
    disabled_pack_items: Vec<String>,
    disabled_pack_resources: Vec<String>,
    reload_pack_recipes: Option<resources::RecipeReloadRule>,
    worldgen_features: Vec<pumpkin_world::generation::native_features::Feature>,
    worldgen_pools: Vec<pumpkin_world::generation::structure::structures::jigsaw::PoolAddition>,
    configured_features: worldgen_configured_features::Registrations,
    worldgen_biome_selectors: Vec<pumpkin_world::generation::native_biomes::Selector>,
    worldgen_surface_rules: Vec<pumpkin_world::generation::native_biomes::SurfaceRule>,
    procedural_structures: pumpkin_world::generation::structure::native::Registry,
    piece_chests: Vec<worldgen_piece_chests::PieceChest>,
    structure_replacements: Vec<worldgen_structure_replacements::Rule>,
    loot_pools: Option<container_loot::PoolCallback>,
    loot_tables: Option<abi::LootAppendTablesFn>,
    map_waypoint_source: Option<(String, abi::MapWaypointSourceFn)>,
    loot_weighted_entries: Vec<container_loot::WeightedEntry>,
    loot_result_transforms: Vec<container_loot::result_transform::Registration>,
    crafting_finishers: Vec<crafting::FinisherRegistration>,
    juvenile_retention: bool,
    pig_litter: Option<pumpkin_core::entity::passive::pig::PigLitter>,
    stand_arms: bool,
    equine_lift: Option<f64>,
    mob_death_rules: mob_ai::MobDeathRules,
    magma_splits: Vec<pumpkin_data::damage::DamageType>,
    living_fall: Option<abi::LivingFallFn>,
    dragon_drops: Vec<dragon_fight_drops::DropRule>,
    native_crafting: Vec<crafting::NativeRegistration>,
    paid_crafting: Vec<crafting::PaidRegistration>,
    custom_effects: Vec<custom_effects::Registration>,
    brewing: brewing::Registration,
    trade_compost: trade_compost::Registration,
    anvil: anvil::Registration,
    native_block_rules: native_block_rules::Registration,
    living_death: Option<abi::LivingDeathObserver>,
    spawner_tick: Option<abi::SpawnerTickObserver>,
    enchantment_support: Vec<enchantments::Support>,
}

/// Occupied tick phases only, so a long interval costs nothing for phases nobody uses.
type Phases = HashMap<usize, HashSet<BlockPos>>;

/// Loaded custom blocks of one world.
struct WorldIndex {
    world: Weak<World>,
    /// Live block entities: entity type -> position sets by tick phase
    /// (`phase(pos, interval)`), so a tick only visits the entities due on it.
    by_type: HashMap<usize, Phases>,
}

#[derive(Default)]
struct Host {
    mods: Mutex<Vec<ContentMod>>,
    commands: Mutex<Vec<PendingCommands>>,
    registry: RwLock<Registry>,
    index: Mutex<Vec<WorldIndex>>,
    /// Console requests waiting for the next tick.
    console: Mutex<Vec<console::Request>>,
    /// Last (tick, position) a player used, so one click fired for both hands acts once.
    last_use: Mutex<HashMap<String, (i32, BlockPos)>>,
}

static HOST: LazyLock<Host> = LazyLock::new(Host::default);
static HAS_INDEXED_ENTITIES: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static HAS_MODS: AtomicBool = AtomicBool::new(false);
static LOADED_MODS: OnceLock<HashSet<String>> = OnceLock::new();

// A panic elsewhere must not take the content host down with it.
fn lock<T: ?Sized>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}
fn read<T>(m: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    m.read().unwrap_or_else(PoisonError::into_inner)
}
fn write<T>(m: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    m.write().unwrap_or_else(PoisonError::into_inner)
}

/// Loads drop-in libraries before Pumpkin creates or loads the worlds.
pub fn load_mods() {
    static LOAD: Once = Once::new();
    LOAD.call_once(|| {
        let started = Instant::now();
        let loaded = native::load_all(std::path::Path::new("mods"), |module, provider, package| {
            let eager = module.pre_world || provider;
            let index = {
                let mut mods = lock(&HOST.mods);
                let index = mods.len();
                mods.push(ContentMod {
                    module,
                    package: package.cloned(),
                    registered: eager,
                    active: false,
                });
                index
            };
            !eager || register_mod(index, module)
        });
        trade_compost::install_components();
        worldgen_features::install();
        worldgen_configured_features::install();
        worldgen_biomes::install();
        worldgen_procedural_structures::install();
        let count = loaded.len();
        let _ = LOADED_MODS.set(loaded);
        if count != 0 {
            HAS_MODS.store(true, Ordering::Relaxed);
            tracing::info!("moddedmc: loaded {count} mods in {:?}", started.elapsed());
        }
    });
}

/// Hooks the host into the server's tick and block events and loads the mods in `mods/`.
/// Call before the server starts ticking.
#[allow(
    clippy::too_many_lines,
    reason = "Keep the ordered server hook registration in one place."
)]
pub fn attach(server: &Arc<Server>) {
    let _ = native::SERVER.set(server.clone());
    console::register_reload_command(server);
    let _ = pumpkin_core::data::player_server::install_menu_recovery(saved_data::recover_menu);
    let _ = pumpkin_core::world::install_durable_entity_pending_hook(saved_data::drop_pending);
    let _ = pumpkin_core::world::install_player_break_hook(
        content::has_player_break_output,
        content::player_break_output,
    );
    let _ = pumpkin_core::world::install_non_player_break_hook(
        content::has_non_player_break_output,
        content::non_player_break_output,
    );
    let _ = pumpkin_core::world::install_protected_cell_hook(
        content::protected_cell,
        content::protected_break,
    );
    let _ = pumpkin_core::world::install_protected_break_context(content::protected_break_context);
    crafting::machine_recipe_view::attach(server);
    companion::attach(server, HAS_MODS.load(Ordering::Relaxed));
    player_actions::attach(server);
    interaction::attach_pre_mine(server);
    let _ = pumpkin_core::entity::projectile::install_controlled_projectile_resume(
        projectile_world::resume,
    );
    let _ = pumpkin_core::entity::item::install_item_destroyed_hook(entities::item_destroyed);
    let _ = pumpkin_core::entity::item::install_item_loss_veto(entities::item_loss);
    let _ = pumpkin_core::entity::item::install_item_explosion_immunity(
        entities::item_explosion_immunity,
    );
    let _ = pumpkin_core::entity::living::install_armor_wear_hook(mob_ai::armor_wear);
    let _ = pumpkin_core::entity::living::install_death_tick_hook(mob_ai::death_tick);
    native_minecarts::install();
    let _ = pumpkin_core::entity::mob::install_target_change_hook(mob_ai::target_changed);
    let _ = pumpkin_core::entity::effect::install_custom_effect_tick(custom_effects::tick);
    let _ = pumpkin_core::entity::install_death_name_hook(mobs::death_name);
    let _ = pumpkin_core::entity::named_entity::install_type_lookup(mobs::selector_kind);
    let _ = pumpkin_core::world::loot::install_looting_bonus_hook(mobs::killer_looting_bonus);
    let _ = pumpkin_core::entity::mob::install_embedded_mob_tick(mobs::lifecycle_tick);
    let _ = pumpkin_core::entity::mob::install_embedded_mob_move(mobs::lifecycle_move);
    let _ = pumpkin_core::entity::mob::install_embedded_mob_profile(mobs::mob_profile);
    let _ = pumpkin_core::entity::mob::install_embedded_mob_push_filter(mobs::allows_push);
    let _ = pumpkin_core::entity::mob::install_embedded_mob_travel(mobs::lifecycle_travel);
    let _ = pumpkin_core::entity::mob::install_embedded_mob_travel_override(
        mobs::lifecycle_travel_override,
    );
    let _ = pumpkin_core::block::registry::install_block_placed_hook(block_placed);
    let _ =
        pumpkin_core::block::registry::install_block_item_placed_hook(content::block_item_placed);
    let _ = pumpkin_core::block::registry::install_player_block_placement_committed_hook(
        content::player_block_placement_committed,
    );
    let _ = pumpkin_core::block::registry::install_player_block_mining_committed_hook(
        content::player_block_mining_committed,
    );
    let _ = pumpkin_core::entity::lightning::install_first_strike_hook(effects::first_strike);
    let _ = pumpkin_core::block::registry::install_player_block_permission_hook(
        content::player_block_permission,
    );
    let _ = pumpkin_core::item::items::bone_meal::install_bonemeal_hook(content::dispatch_bonemeal);
    pack_screen::attach(server);
    server.plugin_manager.register_blocking::<
        pumpkin_core::plugin::api::events::player::player_custom_payload::PlayerCustomPayloadEvent,
        _,
    >(Arc::new(remote_view::InputHandler), EventPriority::Normal, None);
    custom_effects::attach(server);
    distant_lod::attach(server);
    visibility_tags::attach(server);
    inventory_menu::presentation::attach(server);
    inventory_menu::worn_cargo_session::attach(server);
    inventory_menu::recipe_book::attach_events(server);
    crafting::attach_recipe_keys(server);
    let pm = &server.plugin_manager;
    pm.register_blocking::<PlayerJoinEvent, _>(Arc::new(JoinHandler), EventPriority::Normal, None);
    pm.register_blocking::<pumpkin_core::plugin::api::events::player::player_advancement_done::PlayerAdvancementDoneEvent, _>(
        Arc::new(mobs::AdvancementCompletedHandler), EventPriority::Normal, None,
    );
    pm.register_blocking::<pumpkin_core::plugin::api::events::player::player_custom_payload::PlayerCustomPayloadEvent, _>(
        Arc::new(mobs::NamedStatisticsHandler), EventPriority::Normal, None,
    );
    pm.register_blocking::<ServerTickStartEvent, _>(
        Arc::new(TickHandler),
        EventPriority::Normal,
        None,
    );
    pm.register_blocking::<WorldSaveEvent, _>(
        Arc::new(SavedDataSaveHandler),
        EventPriority::Normal,
        None,
    );
    pm.register_blocking::<BlockBreakEvent, _>(Arc::new(BreakHandler), EventPriority::Normal, None);
    pm.register_blocking::<PlayerInteractEvent, _>(
        Arc::new(UseHandler),
        EventPriority::Normal,
        None,
    );
    pm.register_blocking::<DialogClickActionEvent, _>(
        Arc::new(MenuHandler),
        EventPriority::Normal,
        None,
    );
    pm.register_blocking::<EntityDamageEvent, _>(
        Arc::new(mob_ai::HurtHandler),
        EventPriority::Normal,
        None,
    );
    pm.register_blocking::<EntityDamageFinalEvent, _>(
        Arc::new(mob_ai::HurtFinalHandler),
        EventPriority::Normal,
        None,
    );
    pm.register_blocking::<EntityDeathEvent, _>(
        Arc::new(mob_ai::DeathHandler),
        EventPriority::Normal,
        None,
    );
    pm.register_blocking::<EntityDamageAcceptedEvent, _>(
        Arc::new(mob_ai::DamageAcceptedHandler),
        EventPriority::Normal,
        None,
    );
    pm.register_blocking::<EntityDamageObservedEvent, _>(
        Arc::new(mob_ai::DamageObservedHandler),
        EventPriority::Normal,
        None,
    );
    pm.register_blocking::<EntityDamageRejectedEvent, _>(
        Arc::new(mob_ai::DamageRejectedHandler),
        EventPriority::Normal,
        None,
    );
    pm.register_blocking::<pumpkin_core::plugin::api::events::entity::entity_regain_health::EntityRegainHealthEvent, _>(
        Arc::new(mob_ai::HealHandler), EventPriority::Normal, None,
    );
    pm.register_blocking::<EntityPotionEffectEvent, _>(
        Arc::new(effects::EffectVetoHandler),
        EventPriority::Normal,
        None,
    );
    pm.register_blocking::<pumpkin_core::plugin::api::events::player::inventory_close::InventoryCloseEvent, _>(
        Arc::new(mobs::MerchantCloseHandler), EventPriority::Normal, None,
    );
    pm.register_blocking::<EntityDamageEvent, _>(
        Arc::new(equipment::WornHurtHandler),
        EventPriority::Normal,
        None,
    );
    pm.register_blocking::<EntityDamageEvent, _>(
        Arc::new(equipment::CausingWeaponHurtHandler),
        EventPriority::Normal,
        None,
    );
    pm.register_blocking::<EntityDamageEvent, _>(
        Arc::new(equipment::BlockingHurtHandler),
        EventPriority::Normal,
        None,
    );
    pm.register_blocking::<pumpkin_core::plugin::api::events::player::player_custom_payload::PlayerCustomPayloadEvent, _>(
        Arc::new(block_displays::UseDisplay),
        EventPriority::Normal,
        None,
    );
    pm.register_blocking::<PlayerInteractEntityEvent, _>(
        Arc::new(actor_visual::UseVisual),
        EventPriority::Normal,
        None,
    );
    pm.register_blocking::<PlayerInteractEntityEvent, _>(
        Arc::new(mob_ai::UseMobHandler),
        EventPriority::Normal,
        None,
    );
    pm.register_blocking::<PlayerInteractEntityEvent, _>(
        Arc::new(native_minecarts::UseCart),
        EventPriority::Normal,
        None,
    );
    pm.register_blocking::<ServerCommandEvent, _>(
        Arc::new(console::ConsoleHandler),
        EventPriority::Normal,
        None,
    );
    install_commands(server);
    interfaces::watch_shutdown(server);
    content::attach_active_entity_tick_end(server);
    native_mobs::attach(server);
    stats::attach(server);
    live_stats::attach(server);
}

fn give_block(player: &Player, block_id: &str) -> bool {
    let stack = {
        let registry = read(&HOST.registry);
        registry
            .block(block_id)
            .and_then(|i| block_item(&registry.blocks[i]))
    };
    let Some(stack) = stack.or_else(|| {
        let block = pumpkin_data::content::block(block_id)?;
        Some(ItemStack::new(1, Item::from_id(block.item_id)?))
    }) else {
        return false;
    };
    let slot = player.inventory().get_selected_slot() as usize;
    player.inventory().set_stack(slot, stack.clone());
    player.sync_hand_slot(slot, stack);
    true
}

fn show_dialog(player: &Player, dialog: &Dialog, columns: Option<u8>) {
    let ClientPlatform::Java(client) = player.client.as_ref() else {
        return;
    };
    let layout = columns.map(|columns| {
        let mut data = dialog.to_nbt(&client.version.load());
        data.put_int("columns", i32::from(columns));
        data
    });
    let nbt = IdOr::Value(
        layout
            .as_ref()
            .map_or_else(|| DialogNBT::from_dialog(dialog), DialogNBT::from_nbt),
    );
    // A full send queue drops the dialog; the player can use the block again.
    let _ = match client.connection_state.load() {
        ConnectionState::Config => client.try_send_packet(&CConfigShowDialog::new(nbt)),
        ConnectionState::Play => client.try_send_packet(&CPlayShowDialog::new(nbt)),
        _ => false,
    };
}

fn module(mod_idx: usize) -> Option<Native> {
    lock(&HOST.mods).get(mod_idx).map(|m| m.module)
}

// ---------------------------------------------------------------- registry

impl Staging<'_> {
    /// Errors are ABI result codes.
    fn add_block_entity(
        &mut self,
        id: String,
        state_version: u32,
        initial_state: Vec<u8>,
        tick_interval: Option<u32>,
    ) -> Result<u32, i32> {
        if !valid_id(&id) || tick_interval == Some(0) || initial_state.len() > MAX_STATE_BYTES {
            return Err(code::INVALID_DEFINITION);
        }
        if self
            .registry
            .entity_types
            .iter()
            .chain(&self.entity_types)
            .any(|t| t.id == id)
        {
            return Err(code::DUPLICATE_ID);
        }
        let index = self.registry.entity_types.len() + self.entity_types.len();
        self.entity_types.push(EntityType {
            id,
            mod_idx: self.mod_idx,
            state_version,
            initial_state,
            tick_interval,
        });
        u32::try_from(index).map_err(|_| code::INVALID_DEFINITION)
    }

    fn add_block(
        &mut self,
        id: String,
        display_name: String,
        stand_in: &str,
        entity_id: &str,
    ) -> Result<(), i32> {
        if !valid_id(&id) {
            return Err(code::INVALID_DEFINITION);
        }
        if self.registry.block(&id).is_some() || self.blocks.iter().any(|b| b.id == id) {
            return Err(code::DUPLICATE_ID);
        }
        let stand_in_name = stand_in.strip_prefix("minecraft:").unwrap_or(stand_in);
        let stand_in = STAND_INS
            .contains(&stand_in_name)
            .then(|| Block::from_name(stand_in_name))
            .flatten()
            .ok_or(code::UNSUPPORTED_STAND_IN)?;
        // Identity lives on the stand-in's block entity, so every block needs one.
        let entity_type = self
            .entity_types
            .iter()
            .position(|t| t.id == entity_id)
            .map(|i| i + self.registry.entity_types.len())
            .ok_or(code::UNKNOWN_ENTITY_TYPE)?;
        self.blocks.push(BlockType {
            id,
            display_name,
            stand_in,
            entity_type,
        });
        Ok(())
    }
}

const fn ns_char(c: char) -> bool {
    c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-' | '.')
}

/// A resource-location namespace other than `minecraft`.
fn valid_namespace(namespace: &str) -> bool {
    !namespace.is_empty() && namespace != "minecraft" && namespace.chars().all(ns_char)
}

/// Longest accepted mod id; it names folders under config/ and plugins/.
const MAX_MOD_ID_LEN: usize = 64;

/// A namespace that is also a safe, portable folder name: it starts with a letter or digit, does
/// not end with a dot, and is not a Windows device name.
fn valid_mod_id(id: &str) -> bool {
    const DEVICES: [&str; 4] = ["con", "prn", "aux", "nul"];
    let stem = id.split('.').next().unwrap_or(id);
    let device = DEVICES.contains(&stem)
        || ((stem.starts_with("com") || stem.starts_with("lpt"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit());
    valid_namespace(id)
        && id.len() <= MAX_MOD_ID_LEN
        && id.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && !id.ends_with('.')
        && !device
}

/// `namespace:path`, lowercase resource-location characters, and not the vanilla namespace.
fn valid_id(id: &str) -> bool {
    !id.starts_with("minecraft:") && valid_resource_id(id)
}

/// Resource reference syntax, including the vanilla namespace.
fn valid_resource_id(id: &str) -> bool {
    id.split_once(':').is_some_and(|(namespace, path)| {
        !namespace.is_empty()
            && namespace.chars().all(ns_char)
            && !path.is_empty()
            && path.chars().all(|c| ns_char(c) || c == '/')
    })
}

// ---------------------------------------------------------------- tick

struct SavedDataSaveHandler;

impl EventRwHandler<WorldSaveEvent> for SavedDataSaveHandler {
    fn handle<'a>(
        &'a self,
        _server: &'a Arc<Server>,
        _event: &'a mut WorldSaveEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move { saved_data::flush_all() })
    }
}

/// Registry and world loading free a few hundred MB of temporary data before the first tick,
/// and glibc keeps that memory mapped. Hand it back to the OS once, off the tick thread.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn release_startup_heap() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    unsafe extern "C" {
        fn malloc_trim(pad: usize) -> std::ffi::c_int;
    }
    ONCE.call_once(|| {
        // SAFETY: malloc_trim only releases free heap pages and is thread safe.
        std::thread::spawn(|| unsafe { malloc_trim(0) });
    });
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
const fn release_startup_heap() {}

struct TickHandler;

impl EventRwHandler<ServerTickStartEvent> for TickHandler {
    fn handle<'a>(
        &'a self,
        server: &'a Arc<Server>,
        event: &'a mut ServerTickStartEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if event.tick <= 1 {
                register_legacy_mods(server);
                interfaces::server_started();
                content_pack::close_archive_readers();
                release_startup_heap();
            }
            console::run_queued(server);
            mob_ai::journal_pending_deaths();
            saved_data::publish_drops(server).await;
            if event.tick % DISCOVERY_INTERVAL == 0 {
                let started = Instant::now();
                discover(server);
                stats::TIMING.add_discover(started);
            }
            // Pumpkin updates this decision before the start event. Use the same
            // gate as Server::tick: skip frozen waits but dispatch the last step
            // even when no further steps remain queued.
            if server.tick_rate_manager.runs_game_elements() {
                containers::tick_chest_viewers();
                inventory_menu::openers::tick();
                native_minecarts::tick(server, event.tick as u64);
                tick_due(event.tick);
                content::tick(server, event.tick as u64);
                beam_wires::tick(server);
            }
            effects::tick_display(event.tick as u64);
            remote_view::tick();
            custom_effects::project(server, event.tick as u64);
            visibility_tags::project(server);
            mob_presentation::tick(server, event.tick as u64);
            actor_prediction::tick(server, event.tick as u64);
            block_entity_presentation::tick(server);
            world_mesh::tick(server);
            distant_lod::tick(server);
        })
    }
}

struct PendingCommands {
    module: Native,
    legacy: Vec<(String, String, u64)>,
    trees: Vec<interfaces::CommandTree>,
}

fn register_legacy_mods(server: &Server) {
    let pending: Vec<_> = lock(&HOST.mods)
        .iter_mut()
        .enumerate()
        .filter(|(_, entry)| !entry.registered)
        .map(|(index, entry)| {
            entry.registered = true;
            (index, entry.module)
        })
        .collect();
    for (index, module) in pending {
        register_mod(index, module);
    }
    install_commands(server);
}

#[allow(clippy::too_many_lines)]
fn register_mod(mod_idx: usize, module: Native) -> bool {
    let package = lock(&HOST.mods)
        .get(mod_idx)
        .and_then(|entry| entry.package.clone());
    let (
        result,
        entity_types,
        blocks,
        commands,
        command_trees,
        on_stopping,
        on_started,
        on_player_join,
        on_config_reload,
        on_first_strike,
        definitions,
        content_items,
        content_hooks,
        mobs,
        villager_work,
        world_lifecycle,
        ai,
        criterion_triggers,
        custom_statistics,
        advancement_completed,
        target_veto,
        saved_keys,
        player_death_callback,
        player_death_with_kept_inventory_callback,
        player_damage_callback,
        living_knockback_callback,
        living_knockback_source,
        armor_fire_immunity,
        worn_fluid_motion,
        brewed_potion_callback,
        pre_actions,
        projectile_impact_callback,
        hurt_cooldown_callback,
        inventory_menu_kind,
        native_actor_kind,
        minecart_variants,
        native_cart_cargo,
        private_container_kind,
        services,
        player_actions,
        equipment_hooks,
        item_destroyed,
        item_loss,
        item_void,
        item_tick_below,
        item_explosion_immunity,
        item_pickup,
        block_pick,
        journaled_block_pick,
        disabled_structure_sets,
        disabled_pack_items,
        disabled_pack_resources,
        reload_pack_recipes,
        worldgen_features,
        worldgen_pools,
        configured_features,
        worldgen_biome_selectors,
        worldgen_surface_rules,
        procedural_structures,
        piece_chests,
        structure_replacements,
        loot_pools,
        loot_tables,
        map_waypoint_source,
        loot_weighted_entries,
        loot_result_transforms,
        crafting_finishers,
        juvenile_retention,
        pig_litter,
        stand_arms,
        equine_lift,
        mob_death_rules,
        magma_splits,
        living_fall,
        dragon_drops,
        native_crafting,
        paid_crafting,
        custom_effects,
        brewing,
        trade_compost,
        anvil,
        native_block_rules,
        living_death,
        spawner_tick,
        enchantment_support,
    ) = {
        let registry = read(&HOST.registry);
        let mut staging = Staging {
            registry: &registry,
            package: package.as_ref(),
            mod_idx,
            entity_types: Vec::new(),
            blocks: Vec::new(),
            commands: Vec::new(),
            command_trees: Vec::new(),
            on_stopping: None,
            on_started: None,
            on_player_join: None,
            on_config_reload: None,
            on_first_strike: None,
            content: Vec::new(),
            duplicate_content_block: DuplicateContentBlock::default(),
            content_index: std::collections::HashMap::new(),
            content_items: Vec::new(),
            content_item_index: std::collections::HashMap::new(),
            content_hooks: content::Hooks::default(),
            state_cache: content::StateCache::default(),
            mobs: Vec::new(),
            villager_work: None,
            world_lifecycle: None,
            mob_ai: std::collections::BTreeMap::new(),
            criterion_triggers: Vec::new(),
            custom_statistics: Vec::new(),
            advancement_completed: None,
            target_veto: None,
            saved_keys: Vec::new(),
            player_death: None,
            player_death_with_kept_inventory: None,
            player_damage: None,
            living_knockback: None,
            living_knockback_source: None,
            armor_fire_immunity: None,
            worn_fluid_motion: None,
            brewed_potion: None,
            pre_actions: interaction::PreActions::default(),
            projectile_impact: None,
            hurt_cooldown: None,
            inventory_menu: inventory_menu::Registration::default(),
            native_actor: None,
            native_minecarts: Vec::new(),
            native_cart_cargo: None,
            private_container: None,
            services: Vec::new(),
            player_actions: Vec::new(),
            equipment: Vec::new(),
            item_destroyed: None,
            item_loss: None,
            item_void: None,
            item_tick_below: None,
            item_explosion_immunity: None,
            item_pickup: None,
            block_pick: None,
            journaled_block_pick: None,
            disabled_structure_sets: Vec::new(),
            disabled_pack_items: Vec::new(),
            disabled_pack_resources: Vec::new(),
            reload_pack_recipes: None,
            worldgen_features: Vec::new(),
            worldgen_pools: Vec::new(),
            configured_features: worldgen_configured_features::Registrations::new(),
            worldgen_biome_selectors: Vec::new(),
            worldgen_surface_rules: Vec::new(),
            procedural_structures: pumpkin_world::generation::structure::native::Registry::new(),
            piece_chests: Vec::new(),
            structure_replacements: Vec::new(),
            loot_pools: None,
            loot_tables: None,
            map_waypoint_source: None,
            loot_weighted_entries: Vec::new(),
            loot_result_transforms: Vec::new(),
            crafting_finishers: Vec::new(),
            juvenile_retention: false,
            pig_litter: None,
            stand_arms: false,
            equine_lift: None,
            mob_death_rules: mob_ai::MobDeathRules::default(),
            magma_splits: Vec::new(),
            living_fall: None,
            dragon_drops: Vec::new(),
            native_crafting: Vec::new(),
            paid_crafting: Vec::new(),
            custom_effects: Vec::new(),
            brewing: brewing::Registration::default(),
            trade_compost: trade_compost::Registration::default(),
            anvil: anvil::Registration::default(),
            native_block_rules: native_block_rules::Registration::default(),
            living_death: None,
            spawner_tick: None,
            enchantment_support: Vec::new(),
        };
        let result = module.register(&mut staging);
        if let Some(id) = staging.duplicate_content_block.failed_id(result) {
            tracing::error!(
                "moddedmc: {} observed duplicate Content.add_block id={id}",
                module.id
            );
        }
        (
            result,
            staging.entity_types,
            staging.blocks,
            staging.commands,
            staging.command_trees,
            staging.on_stopping,
            staging.on_started,
            staging.on_player_join,
            staging.on_config_reload,
            staging.on_first_strike,
            staging.content,
            staging.content_items,
            staging.content_hooks,
            staging.mobs,
            staging.villager_work,
            staging.world_lifecycle,
            staging.mob_ai,
            staging.criterion_triggers,
            staging.custom_statistics,
            staging.advancement_completed,
            staging.target_veto,
            staging.saved_keys,
            staging.player_death,
            staging.player_death_with_kept_inventory,
            staging.player_damage,
            staging.living_knockback,
            staging.living_knockback_source,
            staging.armor_fire_immunity,
            staging.worn_fluid_motion,
            staging.brewed_potion,
            staging.pre_actions,
            staging.projectile_impact,
            staging.hurt_cooldown,
            staging.inventory_menu,
            staging.native_actor,
            staging.native_minecarts,
            staging.native_cart_cargo,
            staging.private_container,
            staging.services,
            staging.player_actions,
            staging.equipment,
            staging.item_destroyed,
            staging.item_loss,
            staging.item_void,
            staging.item_tick_below,
            staging.item_explosion_immunity,
            staging.item_pickup,
            staging.block_pick,
            staging.journaled_block_pick,
            staging.disabled_structure_sets,
            staging.disabled_pack_items,
            staging.disabled_pack_resources,
            staging.reload_pack_recipes,
            staging.worldgen_features,
            staging.worldgen_pools,
            staging.configured_features,
            staging.worldgen_biome_selectors,
            staging.worldgen_surface_rules,
            staging.procedural_structures,
            staging.piece_chests,
            staging.structure_replacements,
            staging.loot_pools,
            staging.loot_tables,
            staging.map_waypoint_source,
            staging.loot_weighted_entries,
            staging.loot_result_transforms,
            staging.crafting_finishers,
            staging.juvenile_retention,
            staging.pig_litter,
            staging.stand_arms,
            staging.equine_lift,
            staging.mob_death_rules,
            staging.magma_splits,
            staging.living_fall,
            staging.dragon_drops,
            staging.native_crafting,
            staging.paid_crafting,
            staging.custom_effects,
            staging.brewing,
            staging.trade_compost,
            staging.anvil,
            staging.native_block_rules,
            staging.living_death,
            staging.spawner_tick,
            staging.enchantment_support,
        )
    };
    let result = match result {
        code::OK if !services::available(&services) => code::DUPLICATE_ID,
        code::OK if !custom_effects::available(&custom_effects) => code::DUPLICATE_ID,
        result => result,
    };
    if result != code::OK {
        tracing::error!(
            "moddedmc: {} failed to register (code {result}); its content is disabled",
            module.id
        );
        return false;
    }
    let mut registry = write(&HOST.registry);
    for t in &entity_types {
        tracing::info!("moddedmc: registered block entity {}", t.id);
    }
    for b in &blocks {
        tracing::info!(
            "moddedmc: registered block {} (stand-in minecraft:{})",
            b.id,
            b.stand_in.name
        );
    }
    registry.entity_types.extend(entity_types);
    registry.blocks.extend(blocks);
    drop(registry);
    if let Some(callback) = on_stopping {
        interfaces::register_stopping(callback);
    }
    if let Some(callback) = on_started {
        interfaces::register_started(callback);
    }
    if let Some(callback) = on_player_join {
        interfaces::register_join(callback);
    }
    if let Some(callback) = on_config_reload {
        interfaces::register_config_reload(module.id, callback);
    }
    if let Some(callback) = on_first_strike {
        effects::register_first_strike(callback);
    }
    if let Some(registered) = content_hooks.vanilla_lightning_victim {
        effects::register_vanilla_lightning_victim(registered);
    }
    projectile_world::commit_resume(module.id, content_hooks.projectile_resume);
    content::register(mod_idx, definitions, content_items, &content_hooks);
    mobs::register(module.id, mobs);
    mobs::register_villager_work(villager_work);
    world_lifecycle::commit(world_lifecycle);
    mob_ai::register(ai);
    for id in criterion_triggers {
        let _ = pumpkin_core::entity::player::advancement::trigger::register_custom_trigger(&id);
    }
    mobs::register_custom_statistics(custom_statistics);
    mobs::register_advancement_completed(advancement_completed);
    mob_ai::register_target_veto(target_veto);
    saved_data::register(module.id, saved_keys);
    player_death::register(module.id, player_death_callback);
    player_death::register_kept_inventory(player_death_with_kept_inventory_callback);
    player_damage::register(player_damage_callback);
    living_knockback::register(living_knockback_callback);
    living_knockback::register_source(living_knockback_source);
    worn_armor::register(armor_fire_immunity);
    worn_armor::register_motion(worn_fluid_motion);
    interaction::register_brewed_potion(brewed_potion_callback);
    interaction::register_pre_actions(&pre_actions);
    entities::register_projectile_impact(projectile_impact_callback);
    mob_ai::register_hurt_cooldown(hurt_cooldown_callback);
    inventory_menu::register(module.id, mod_idx, inventory_menu_kind);
    native_entity::register(module.id, native_actor_kind);
    native_minecarts::commit(minecart_variants);
    native_minecarts::cargo::commit(native_cart_cargo);
    private_container::commit(module.id, private_container_kind);
    services::commit(services);
    player_actions::commit(player_actions);
    equipment::register(equipment_hooks);
    entities::register_item_destroyed(item_destroyed);
    entities::register_item_loss(item_loss);
    stacks::register_item_void(item_void);
    stacks::register_item_tick_below(item_tick_below);
    entities::register_item_explosion_immunity(item_explosion_immunity);
    player_transactions::register_transfer_hooks(
        module.id,
        item_pickup,
        block_pick,
        journaled_block_pick,
    );
    for id in disabled_structure_sets {
        pumpkin_world::generation::generator::disable_structure_set(&id);
    }
    resources::commit_pack_filters(
        module.id,
        disabled_pack_items,
        disabled_pack_resources,
        reload_pack_recipes,
    );
    worldgen_features::commit(worldgen_features, worldgen_pools);
    worldgen_configured_features::commit(configured_features);
    worldgen_biomes::commit(worldgen_biome_selectors, worldgen_surface_rules);
    worldgen_procedural_structures::commit(procedural_structures);
    worldgen_piece_chests::commit(piece_chests);
    worldgen_structure_replacements::commit(structure_replacements);
    container_loot::register(loot_pools);
    container_loot::commit_tables(loot_tables);
    interaction::map_waypoint::commit_source(module.id, mod_idx, map_waypoint_source);
    container_loot::commit_weighted_entries(loot_weighted_entries);
    container_loot::result_transform::commit(loot_result_transforms);
    crafting::register_finishers(module.id, crafting_finishers);
    if juvenile_retention {
        pumpkin_core::entity::ageable::enable_juvenile_retention();
    }
    if let Some(rule) = pig_litter {
        pumpkin_core::entity::passive::pig::set_pig_litter(rule);
    }
    if stand_arms {
        pumpkin_core::entity::decoration::armor_stand::enable_default_arms();
    }
    mob_ai::commit_equine_lift(equine_lift);
    mob_death_rules.commit();
    mob_ai::register_magma_splits(magma_splits);
    mob_ai::register_living_fall(living_fall);
    dragon_fight_drops::commit(dragon_drops);
    crafting::register_native_serializers(native_crafting);
    crafting::register_paid_recipes(module.id, paid_crafting);
    custom_effects::commit(custom_effects);
    brewing::commit(brewing);
    trade_compost::commit(trade_compost);
    anvil::commit(anvil);
    native_block_rules::commit(native_block_rules);
    living_death::commit(living_death);
    spawner_ticks::commit(spawner_tick);
    enchantments::commit(enchantment_support);
    lock(&HOST.commands).push(PendingCommands {
        module,
        legacy: commands,
        trees: command_trees,
    });
    if let Some(entry) = lock(&HOST.mods).get_mut(mod_idx) {
        entry.active = true;
    }
    true
}

fn install_commands(server: &Server) {
    let pending = std::mem::take(&mut *lock(&HOST.commands));
    let mut nodes = Vec::new();
    for PendingCommands {
        module,
        legacy,
        trees,
    } in pending
    {
        for tree in trees {
            if let Some(node) = interfaces::build_tree(server, module, tree) {
                nodes.push(node);
            }
        }
        for (name, description, tag) in legacy {
            tracing::info!("moddedmc: registered command /{name} ({})", module.id);
            nodes.push(native::build_command(module, name, description, tag));
        }
    }
    native::install_commands(server, &nodes);
}

pub use content::{open_world, open_world_for_conversion};

/// Tags a freshly placed stand-in with its custom block identity and indexes it.
fn adopt_placed(world: &Arc<World>, pos: BlockPos, block_idx: usize) -> bool {
    let registry = read(&HOST.registry);
    let block = &registry.blocks[block_idx];
    // The stand-in must have been placed and created its block entity.
    if world.get_block(&pos).id != block.stand_in.id || world.get_block_entity(&pos).is_none() {
        return false;
    }
    let entity = &registry.entity_types[block.entity_type];
    write_identity(world, &pos, block, entity);
    index_insert(world, pos, block.entity_type, phase_count(entity));
    true
}

/// Tells the owning mod a block was placed and applies the initial state it returns.
fn notify_placed(
    world: &Arc<World>,
    pos: BlockPos,
    block_idx: usize,
    player: Option<&Arc<Player>>,
) {
    let (entity_type, mod_idx, state) = {
        let registry = read(&HOST.registry);
        let entity_type = registry.blocks[block_idx].entity_type;
        let def = &registry.entity_types[entity_type];
        (entity_type, def.mod_idx, def.initial_state.clone())
    };
    let Some(module) = module(mod_idx) else {
        return;
    };
    let returned = module.place_block(&BlockArgs {
        entity_type,
        pos,
        world,
        state: &state,
        player,
    });
    if let Some((_, state)) = returned.into_iter().find(|(key, _)| *key == 0)
        && state.len() <= MAX_STATE_BYTES
    {
        write_state(world, &pos, &state);
    }
}

fn write_identity(world: &World, pos: &BlockPos, block: &BlockType, entity: &EntityType) {
    world.set_block_entity_custom_data(
        pos,
        NAMESPACE,
        KEY_ID,
        NbtTag::String(block.id.as_str().into()),
    );
    world.set_block_entity_custom_data(
        pos,
        NAMESPACE,
        KEY_VERSION,
        NbtTag::Int(entity.state_version.cast_signed()),
    );
    write_state(world, pos, &entity.initial_state);
}

fn write_state(world: &World, pos: &BlockPos, state: &[u8]) {
    let bytes: Box<[i8]> = state.iter().map(|b| b.cast_signed()).collect();
    world.set_block_entity_custom_data(pos, NAMESPACE, KEY_STATE, NbtTag::ByteArray(bytes));
}

fn read_state(world: &World, pos: &BlockPos, def: &EntityType) -> Option<Vec<u8>> {
    if !state_version_matches(world, pos, def) {
        return None;
    }
    decode_state(world.get_block_entity_custom_data(pos, NAMESPACE, KEY_STATE)?)
}

fn decode_state(tag: NbtTag) -> Option<Vec<u8>> {
    match tag {
        NbtTag::ByteArray(bytes) if bytes.len() <= MAX_STATE_BYTES => {
            Some(bytes.iter().map(|b| b.cast_unsigned()).collect())
        }
        _ => None,
    }
}

fn read_block_id(world: &World, pos: &BlockPos) -> Option<String> {
    // Pumpkin loads a block entity's custom data only when the entity is woken.
    let _ = world.get_block_entity(pos);
    match world.get_block_entity_custom_data(pos, NAMESPACE, KEY_ID)? {
        NbtTag::String(id) => Some(id.into()),
        _ => None,
    }
}

/// Phases per entity type: one per tick of its interval (event-driven types use one).
fn phase_count(def: &EntityType) -> u32 {
    def.tick_interval.unwrap_or(1)
}

/// Stable per-position phase, so equal-interval block entities spread over the interval
/// instead of all ticking on the same tick.
fn phase(pos: &BlockPos, phases: u32) -> usize {
    let mix = (pos.0.x.cast_unsigned().wrapping_mul(73_856_093))
        ^ (pos.0.y.cast_unsigned().wrapping_mul(19_349_663))
        ^ (pos.0.z.cast_unsigned().wrapping_mul(83_492_791));
    (mix % phases.max(1)) as usize
}

fn insert_phased(
    by_type: &mut HashMap<usize, Phases>,
    entity_type: usize,
    phases: u32,
    pos: BlockPos,
) {
    by_type
        .entry(entity_type)
        .or_default()
        .entry(phase(&pos, phases))
        .or_default()
        .insert(pos);
}

fn index_insert(world: &Arc<World>, pos: BlockPos, entity_type: usize, phases: u32) {
    let mut index = lock(&HOST.index);
    let i = index
        .iter()
        .position(|w| w.world.as_ptr() == Arc::as_ptr(world))
        .unwrap_or_else(|| {
            index.push(WorldIndex {
                world: Arc::downgrade(world),
                by_type: HashMap::new(),
            });
            index.len() - 1
        });
    insert_phased(&mut index[i].by_type, entity_type, phases, pos);
    HAS_INDEXED_ENTITIES.store(true, std::sync::atomic::Ordering::Release);
}

fn index_remove(world: &Arc<World>, pos: &BlockPos) {
    let mut index = lock(&HOST.index);
    if let Some(entry) = index
        .iter_mut()
        .find(|w| w.world.as_ptr() == Arc::as_ptr(world))
    {
        for phases in entry.by_type.values_mut() {
            phases.retain(|_, positions| {
                positions.remove(pos);
                !positions.is_empty()
            });
        }
    }
}

/// Rebuilds the index from the custom data of live block entities.
fn discover(server: &Arc<Server>) {
    let registry = read(&HOST.registry);
    if registry.blocks.is_empty() {
        return;
    }
    let mut index = Vec::new();
    for world in server.worlds.load().iter() {
        let mut by_type: HashMap<usize, Phases> = HashMap::new();
        for entry in &world.custom_block_entity_data {
            let pos = *entry.key();
            let Some(id) = entry
                .value()
                .get_compound(NAMESPACE)
                .and_then(|c| c.get_string(KEY_ID))
            else {
                continue;
            };
            let Some(block_idx) = registry.block(id) else {
                continue;
            };
            // Pumpkin keeps custom data of unloaded chunks around; only tick live block entities.
            let live = world
                .block_entities
                .get(&pos.chunk_position())
                .is_some_and(|chunk| chunk.contains_key(&pos));
            if live {
                let entity_type = registry.blocks[block_idx].entity_type;
                let phases = phase_count(&registry.entity_types[entity_type]);
                insert_phased(&mut by_type, entity_type, phases, pos);
            }
        }
        index.push(WorldIndex {
            world: Arc::downgrade(world),
            by_type,
        });
    }
    let non_empty = index.iter().any(|w| {
        w.by_type
            .values()
            .any(|phases| phases.values().any(|positions| !positions.is_empty()))
    });
    *lock(&HOST.index) = index;
    HAS_INDEXED_ENTITIES.store(non_empty, std::sync::atomic::Ordering::Release);
}

/// One mod's due block entities in one world.
struct Batch {
    world: Arc<World>,
    mod_idx: usize,
    /// (entity type, position, state)
    entries: Vec<(usize, BlockPos, Vec<u8>)>,
}

fn tick_due(tick: i32) {
    if !HAS_INDEXED_ENTITIES.load(std::sync::atomic::Ordering::Acquire) {
        return;
    }
    let Ok(tick) = u64::try_from(tick) else {
        return;
    };
    let started = Instant::now();
    let batches = collect_batches();
    stats::TIMING.add_collect(started, batches.iter().map(|b| b.entries.len()).sum());
    for batch in batches {
        let Some(module) = module(batch.mod_idx) else {
            continue;
        };
        let entries: Vec<abi::TickEntry> = batch
            .entries
            .iter()
            .map(|(entity_type, pos, state)| abi::TickEntry {
                entity_type: u32::try_from(*entity_type).unwrap_or(u32::MAX),
                pos: native::pos(*pos),
                state: Str::new(state),
            })
            .collect();
        let started = Instant::now();
        let changed = module.tick(tick, &batch.world, &entries);
        stats::TIMING.add_call(started);
        let started = Instant::now();
        for (index, state) in changed {
            let Some((_, pos, _)) = usize::try_from(index)
                .ok()
                .and_then(|i| batch.entries.get(i))
            else {
                continue;
            };
            if state.len() > MAX_STATE_BYTES {
                tracing::error!(
                    "moddedmc: {} returned an oversized state at {pos:?}; discarded",
                    module.id
                );
                continue;
            }
            write_state(&batch.world, pos, &state);
        }
        stats::TIMING.add_apply(started);
    }
}

fn collect_batches() -> Vec<Batch> {
    let registry = read(&HOST.registry);
    let index = lock(&HOST.index);
    let mut batches: Vec<Batch> = Vec::new();
    for world_index in index.iter() {
        let Some(world) = world_index.world.upgrade() else {
            continue;
        };
        // The server iteration counter advances even while frozen. Use the
        // world's simulation clock so interval phases are not skipped on resume.
        let tick = world.get_world_age();
        for (&entity_type, phases) in &world_index.by_type {
            let def = &registry.entity_types[entity_type];
            let Some(interval) = def.tick_interval else {
                continue;
            };
            let Some(positions) = phases.get(&(tick.rem_euclid(i64::from(interval)) as usize))
            else {
                continue;
            };
            if positions.is_empty() {
                continue;
            }
            let batch_idx = batches
                .iter()
                .position(|b| b.mod_idx == def.mod_idx && Arc::ptr_eq(&b.world, &world))
                .unwrap_or_else(|| {
                    batches.push(Batch {
                        world: world.clone(),
                        mod_idx: def.mod_idx,
                        entries: Vec::new(),
                    });
                    batches.len() - 1
                });
            let batch = &mut batches[batch_idx];
            for pos in positions {
                let Some(state) = read_state(&world, pos, def) else {
                    continue;
                };
                batch.entries.push((entity_type, *pos, state));
            }
        }
    }
    batches.retain(|b| !b.entries.is_empty());
    batches
}

/// Fails closed: state saved under another layout version is not handed to the mod.
fn state_version_matches(world: &World, pos: &BlockPos, def: &EntityType) -> bool {
    let saved = world.get_block_entity_custom_data(pos, NAMESPACE, KEY_VERSION);
    let ok = version_matches(saved.as_ref(), def.state_version);
    if !ok {
        tracing::warn!(
            "moddedmc: {} at {pos:?} has state version {saved:?}, expected {}; skipped",
            def.id,
            def.state_version
        );
    }
    ok
}

const fn version_matches(saved: Option<&NbtTag>, expected: u32) -> bool {
    matches!(saved, Some(NbtTag::Int(v)) if v.cast_unsigned() == expected)
}

// ---------------------------------------------------------------- block events

/// Gives a stand-in placed from a custom block item its identity in the same placement, so a
/// later replacement at the position can't inherit it.
fn block_placed(
    world: &Arc<World>,
    player: &Arc<Player>,
    stack: &ItemStack,
    pos: BlockPos,
    block: &'static Block,
) {
    if !is_block_item(stack, block) {
        return;
    }
    let Some(NbtTag::String(id)) = stack.get_custom_data(NAMESPACE, ITEM_BLOCK_KEY) else {
        return;
    };
    let block_idx = {
        let registry = read(&HOST.registry);
        let Some(block_idx) = registry.block(&id) else {
            tracing::warn!("moddedmc: placed item for unknown block {id}; placed as vanilla");
            return;
        };
        if registry.blocks[block_idx].stand_in.id != block.id {
            return;
        }
        block_idx
    };
    if adopt_placed(world, pos, block_idx) {
        notify_placed(world, pos, block_idx, Some(player));
    }
}

fn is_block_item(stack: &ItemStack, block: &Block) -> bool {
    Item::from_registry_key(block.name).is_some_and(|item| item.id == stack.item.id)
}

struct BreakHandler;

impl EventRwHandler<BlockBreakEvent> for BreakHandler {
    fn handle<'a>(
        &'a self,
        _server: &'a Arc<Server>,
        event: &'a mut BlockBreakEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if event.cancelled() {
                return;
            }
            let pos = event.block_position;
            let world = &event.world;
            let Some(id) = read_block_id(world, &pos) else {
                return;
            };
            index_remove(world, &pos);
            notify_broken(world, pos, &id, event.player.as_ref());
            if !event.drop {
                return;
            }
            let registry = read(&HOST.registry);
            let Some(block) = registry.block(&id).map(|i| &registry.blocks[i]) else {
                // Unknown to this server (mod removed): let the stand-in drop as vanilla.
                return;
            };
            if let Some(stack) = block_item(block) {
                event.drop = false;
                world.drop_stack(&pos, stack);
                tracing::info!("moddedmc: broke {id} at {pos:?}; dropped its item");
            }
        })
    }
}

/// Tells the owning mod one of its blocks is being broken, with its final state.
fn notify_broken(world: &Arc<World>, pos: BlockPos, id: &str, player: Option<&Arc<Player>>) {
    let found = {
        let registry = read(&HOST.registry);
        registry.block(id).and_then(|b| {
            let entity_type = registry.blocks[b].entity_type;
            let def = &registry.entity_types[entity_type];
            let state = read_state(world, &pos, def)?;
            Some((entity_type, def.mod_idx, state))
        })
    };
    let Some((entity_type, mod_idx, state)) = found else {
        return;
    };
    let Some(module) = module(mod_idx) else {
        return;
    };
    module.break_block(&BlockArgs {
        entity_type,
        pos,
        world,
        state: &state,
        player,
    });
}

/// The item that places `block`: its stand-in item tagged with the block id.
fn block_item(block: &BlockType) -> Option<ItemStack> {
    let item = Item::from_registry_key(block.stand_in.name)?;
    let mut stack = ItemStack::new(1, item);
    stack.set_custom_data(
        NAMESPACE,
        ITEM_BLOCK_KEY,
        NbtTag::String(block.id.as_str().into()),
    );
    stack.set_custom_name(block.display_name.clone());
    Some(stack)
}

struct JoinHandler;

impl EventRwHandler<PlayerJoinEvent> for JoinHandler {
    fn handle<'a>(
        &'a self,
        _server: &'a Arc<Server>,
        event: &'a mut PlayerJoinEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            interfaces::player_join(&event.player);
        })
    }
}

struct UseHandler;

impl EventRwHandler<PlayerInteractEvent> for UseHandler {
    fn handle<'a>(
        &'a self,
        server: &'a Arc<Server>,
        event: &'a mut PlayerInteractEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if event.cancelled() || !event.action.is_right_click() {
                return;
            }
            let Some(pos) = event.clicked_pos else { return };
            let world = event.player.world();
            let Some(id) = read_block_id(&world, &pos) else {
                return;
            };
            let (entity_type, mod_idx, state) = {
                let registry = read(&HOST.registry);
                let Some(block_idx) = registry.block(&id) else {
                    return;
                };
                let entity_type = registry.blocks[block_idx].entity_type;
                let def = &registry.entity_types[entity_type];
                (entity_type, def.mod_idx, read_state(&world, &pos, def))
            };
            // Custom blocks replace the stand-in's own interaction (e.g. opening the barrel).
            event.set_cancelled(true);

            let tick = server.tick_count.load(std::sync::atomic::Ordering::Relaxed);
            let player_name = event.player.gameprofile.name.clone();
            let repeated = {
                let mut last_use = lock(&HOST.last_use);
                // Only a repeat within the same tick matters, so older records are dropped.
                last_use.retain(|_, (used, _)| *used == tick);
                last_use.insert(player_name, (tick, pos)) == Some((tick, pos))
            };
            if repeated {
                return;
            }
            let Some(state) = state else {
                return;
            };
            let Some(module) = module(mod_idx) else {
                return;
            };
            let returned = module.use_block(&BlockArgs {
                entity_type,
                pos,
                world: &world,
                state: &state,
                player: Some(&event.player),
            });
            for (key, value) in returned {
                match key {
                    0 if value.len() <= MAX_STATE_BYTES => write_state(&world, &pos, &value),
                    1 => event.player.send_system_message_raw(
                        &TextComponent::text(String::from_utf8_lossy(&value).into_owned()),
                        true,
                    ),
                    _ => {}
                }
            }
        })
    }
}

/// Menu clicks go to every mod; each acts only on its own action ids.
struct MenuHandler;

impl EventRwHandler<DialogClickActionEvent> for MenuHandler {
    fn handle<'a>(
        &'a self,
        _server: &'a Arc<Server>,
        event: &'a mut DialogClickActionEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let mods: Vec<Native> = lock(&HOST.mods)
                .iter()
                .filter(|m| m.active)
                .map(|m| m.module)
                .collect();
            for module in mods {
                module.menu_click(&event.player, &event.id);
            }
        })
    }
}
