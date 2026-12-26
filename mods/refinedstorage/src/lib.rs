//! Refined Storage v3.2.1 native port. Controller-owned networks,
//! eight-slot persistent storage disks, real 3x3 crafting-grid recipe matching
//! and host-mediated atomic external inventory automation.
mod autocrafting;
mod blocks;
mod bridge;
mod colors;
mod configuration_card;
mod constructor;
mod craft;
mod destructor;
mod detector;
mod disk;
mod disk_interface;
mod energy;
mod export_status;
mod fluid_processing;
mod fluid_storage;
mod grid_preferences;
mod grid_search;
mod grid_transfer;
mod interface;
mod item_exchange;
mod item_storage;
mod manager;
mod matrix;
mod matrix_menu;
mod mixed_export;
mod mixed_fluid;
mod mixed_import;
mod monitor;
mod monitor_visual;
mod network;
mod pattern_station;
mod player_storage;
mod portable_grid;
mod processing;
mod provider_clock;
mod provider_priority;
mod regulator;
mod relay;
mod release_block_components;
mod release_block_defaults;
mod release_catalog;
mod release_finishers;
mod release_layouts;
mod release_machine_owners;
mod release_models;
mod release_placement;
mod release_saved_fields;
mod release_scalar_components;
mod request;
mod security_card;
mod security_manager;
mod settings;
mod special;
mod stack;
mod storage_monitor;
mod storage_policy;

mod task;
mod transfer;
mod upgrade;
mod wireless;
mod wireless_energy;
mod wrench;

use moddedmc_api::{
    InterfaceUnavailable, Mod, Player, Pos, RegistrationError, Registry,
    containers::{self, Containers, MixedItemTransfer, Transfers},
    content::{self, Content, ContentEvent, World, WorldExtension},
    crafting::{self, Crafting, RecipeMatch},
    effects::{self, Effects},
    entities::{self, Entities, EntitiesExtension},
    fluid_world::{self, FluidRegistration, FluidRegistry, FluidWorld, MixedFluidTransfer},
    interaction::{
        self, BlockUseResult, Interaction, InteractionExtension, ItemUse, ItemUsePhase,
        ItemUseResult, PlayerWillDestroy, UseBlock,
    },
    inventory_menu::{
        self, Access, Action, ActionSlots, Actions, Control, Cursor, Managed, ManagedSlots,
        MenuKind,
    },
    items::{self, Item, Items},
    mobs::{self, Mobs, MobsExtension},
    multi_entity_cas::{self, MultiEntityCas, MultiEntityPlayerCas},
    player_transactions::{self, DurableBlockOverflowGive, Transactions},
    stacks::{self, ItemStacks, StacksExtension},
    tags::{self, Tags},
    text_localization::{self, StackText},
};
use network::{Network, Role};
use stack::{Request, Stack};
use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
};

const MENU_SLOTS: usize = 54;
const PER_PAGE: usize = 45;
const PREVIOUS: u64 = 500;
const NEXT: u64 = 501;
const CLEAR_PATTERN: u64 = 502;
const CRAFT_RECIPE: u64 = 503;
const PORT_TOGGLE: u64 = 504;
const PORT_POWER: u64 = 505;
const PORT_CLEAR: u64 = 506;
const PORT_FUZZY: u64 = 517;
const PORT_SCHEDULE: u64 = 519;
const PORT_RESOURCE: u64 = 523;
const PATTERN_FUZZY: u64 = 520;
const CYCLE_RECIPE: u64 = 507;
const VIEW_TYPE: u64 = 508;
const CRAFT_STACK: u64 = 509;
const DESTRUCTOR_PICKUP: u64 = 510;
const DESTRUCTOR_RESOURCE: u64 = 522;
const DETECTOR_MODE: u64 = 511;
const DETECTOR_FUZZY: u64 = 518;
const DETECTOR_RESOURCE: u64 = 521;
const SORTING_TYPE: u64 = 512;
const SORTING_DIRECTION: u64 = 513;
const CLEAR_TO_INVENTORY: u64 = 514;
const WIRELESS_DEPOSIT: u64 = 515;
const WIRELESS_DEPOSIT_BACK: u64 = 516;
const WIRELESS_DEPOSIT_SLOT: u64 = 1700;
const STORAGE_ACCESS: u64 = 1600;
const STORAGE_FILTER: u64 = 1601;
const STORAGE_FUZZY: u64 = 1602;
const STORAGE_VOID: u64 = 1603;
const STORAGE_REDSTONE: u64 = 1604;
const STORAGE_INSERT_UP: u64 = 1605;
const STORAGE_INSERT_DOWN: u64 = 1606;
const STORAGE_EXTRACT_UP: u64 = 1607;
const STORAGE_EXTRACT_DOWN: u64 = 1608;
const STORAGE_CLEAR: u64 = 1609;
const STORAGE_REMOVE: u64 = 1610;
const STORAGE_RESOURCE: u64 = STORAGE_REMOVE + storage_policy::SLOTS as u64;
const REMOVE_UPGRADE: u64 = 1500;
const DETECTOR_STEP: u64 = 1510;
const DETECTOR_DECIMAL_STEP: u64 = 1520;
const EXTERNAL_ALLOW: u64 = 600;
const EXTERNAL_INSERT: u64 = 601;
const EXTERNAL_EXTRACT: u64 = 602;
const EXTERNAL_PRIORITY_UP: u64 = 603;
const EXTERNAL_PRIORITY_DOWN: u64 = 604;
const EXTERNAL_POWER: u64 = 605;
const EXTERNAL_CLEAR: u64 = 606;
const EXTERNAL_FUZZY: u64 = 607;
const EXTERNAL_RESOURCE: u64 = 608;
const AUTO_QUEUE: u64 = 900;
const AUTO_EJECT: u64 = 920;
const AUTO_POWER: u64 = 950;
const AUTO_LOCK_MODE: u64 = 951;
const AUTO_MANAGER_VISIBLE: u64 = 970;
const AUTO_REMOVE_UPGRADE: u64 = 952;
const PATTERN_SELECT: u64 = 960;
const AUTO_DEQUEUE: u64 = 980;
const PROCESSING_INPUT_SELECT: u64 = 1300;
const PROCESSING_OUTPUT_SELECT: u64 = 1320;
const PROCESSING_CLEAR_INPUTS: u64 = 1340;
const PROCESSING_CLEAR_OUTPUTS: u64 = 1341;
const PROCESSING_TOGGLE_MODE: u64 = 1342;
const PROCESSING_ALTERNATIVES: u64 = 1343;
const PROCESSING_SAMPLE_TYPE: u64 = 1344;
const PROCESSING_ROW_UP: u64 = 1345;
const PROCESSING_ROW_DOWN: u64 = 1346;
const PROCESSING_ALTERNATIVE: u64 = 1350;
const STONECUTTER_INPUT: u64 = 1400;
const SMITHING_INPUT: u64 = 1401;
const PATTERN_EDITOR_CLEAR: u64 = 1404;
const STONECUTTER_OUTPUT: u64 = 1410;
const REMOVE_FILTER: u64 = 700;
const EJECT_DISK: u64 = 800;
const REQUEST: u64 = 1000;
const SESSION_TTL: u64 = 20 * 60 * 5;

#[derive(Clone, Copy)]
struct Runtime {
    content: Content,
    containers: Containers,
    transfers: Transfers,
    mixed_item: MixedItemTransfer,
    native_inventory: containers::NativeInventoryTransfer,
    multi_entity_cas: MultiEntityCas,
    multi_entity_player: MultiEntityPlayerCas,
    player_transactions: Transactions,
    block_overflow_give: DurableBlockOverflowGive,
    crafting: Crafting,
    recipe_transfers: moddedmc_api::managed_recipe_transfer::Transfers,
    result_actions: inventory_menu::ResultActions,
    catalogue: inventory_menu::ManagedCatalogue,
    catalogue_transfer: containers::CatalogueTransfer,
    result_transfer: containers::MenuResultTransfer,
    menus: Actions,
    cursor: Cursor,
    stacks: ItemStacks,
    text: StackText,
    localization: text_localization::TextLocalization,
    fluid_registry: FluidRegistry,
    fluid_registration: FluidRegistration,
    fluid_world: FluidWorld,
    mixed_fluid: MixedFluidTransfer,
    /// Missing on a host without tag memberships; ingredients then take only their input.
    tags: Option<Tags>,
    kind: MenuKind,
    managed: Managed,
    entities: Entities,
    mobs: Mobs,
    effects: Effects,
    /// The Crafting Grid's menus, whose matrix slots hold real items.
    matrix_kind: MenuKind,
    registered_wheel: bool,
    local_provider_ticks: bool,
}
static RUNTIME: OnceLock<Runtime> = OnceLock::new();
// Menu-action callbacks currently fan out to every registered mod. Allocate a
// unique high-bit session namespace so another mod's stock menu cannot reuse
// the same numeric inventory id and accidentally authorize an old action.
static NEXT_SESSION: AtomicU64 = AtomicU64::new(0x5253_0000_0000_0001);
static OPERATIONS: Mutex<()> = Mutex::new(());
static SESSIONS: LazyLock<Mutex<HashMap<u64, Session>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
pub(crate) static HAS_MONITOR_SESSIONS: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
/// Loaded automation sites; rebuilt from ordered block events each start.
static PORTS: LazyLock<Mutex<HashMap<String, HashMap<Pos, u64>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static HAS_PORTS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[derive(Clone, Copy)]
struct Early {
    content: Content,
    containers: Containers,
    transfers: Transfers,
    mixed_item: MixedItemTransfer,
    native_inventory: containers::NativeInventoryTransfer,
    multi_entity_cas: MultiEntityCas,
    multi_entity_player: MultiEntityPlayerCas,
    player_transactions: Transactions,
    block_overflow_give: DurableBlockOverflowGive,
    crafting: Crafting,
    recipe_transfers: moddedmc_api::managed_recipe_transfer::Transfers,
    result_actions: inventory_menu::ResultActions,
    catalogue: inventory_menu::ManagedCatalogue,
    catalogue_transfer: containers::CatalogueTransfer,
    result_transfer: containers::MenuResultTransfer,
    interaction: Interaction,
    menus: Actions,
    cursor: Cursor,
    stacks: ItemStacks,
    text: StackText,
    localization: text_localization::TextLocalization,
    fluid_registry: FluidRegistry,
    fluid_registration: FluidRegistration,
    fluid_world: FluidWorld,
    mixed_fluid: MixedFluidTransfer,
    items: Items,
    item_defaults: items::ItemDefaults,
    block_item_defaults: items::BlockItemDefaults,
    managed: Managed,
    entities: Entities,
    mobs: Mobs,
    effects: Effects,
}
static EARLY: OnceLock<Early> = OnceLock::new();

#[derive(Clone)]
struct Session {
    owner: String,
    owner_uuid: Option<String>,
    dimension: String,
    site: Pos,
    /// The view shown, which differs from `block` for a wireless monitor.
    role: Role,
    block: Role,
    incarnation: u64,
    state: u32,
    created: u64,
    page: usize,
    opened: Opened,
    grid: Option<grid_search::Grid>,
    wired_grid: Option<bridge::WiredGrid>,
    /// Mod block NBT at open time; see `same_view`.
    snapshot: Vec<u8>,
    /// The autocrafting request screen's resource and amount, over this site.
    request: Option<(autocrafting::Resource, request::Quantity)>,
    preview_browser: request::Browser,
    processing_amount: Option<processing::AmountSlot>,
    priority_edit: Option<provider_priority::Edit>,
    station: bool,
    processing_row: usize,
    /// Exact displayed inventory stacks for a wireless deposit selection.
    deposit: Option<Vec<Option<Stack>>>,
    /// The Autocrafting Monitor's tasks, in the order it listed them.
    tasks: Vec<monitor::Listed>,
    monitor_selected: Option<monitor::Listed>,
    /// A Crafting Grid view's matrix and slots as last shown.
    matrix: Option<matrix::Matrix>,
    manager: Option<manager::Page>,
    manager_search: String,
    text_player: Option<i32>,
    bridge_status: Option<String>,
    shown: Vec<Option<Vec<u8>>>,
}

impl Session {
    /// Do not let a stale charged Monitor inherit a different antenna route
    /// or a new same-coordinate card after a Receiver is cut or replaced.
    fn monitor_route_matches(&self, api: Runtime, world: World<'_>, player: &Player<'_>) -> bool {
        self.wired_grid
            .filter(|_| self.opened.monitor())
            .is_none_or(|bound| {
                current_wireless_site(api, world, player, self.opened)
                    .is_some_and(|access| access.site == self.site && access.wired == Some(bound))
            })
    }

    fn can_interact(&self, api: Runtime, world: World<'_>, player: &Player<'_>) -> bool {
        self.owner == player.name()
            && self.owner_uuid == security_manager::player_uuid(player)
            && world.dimension_id() == Some(self.dimension.as_str())
            && moddedmc_api::tick_count().saturating_sub(self.created) <= SESSION_TTL
            && if self.opened.wireless() {
                wireless_access(api, world, player, self.site, self.opened)
                    && self
                        .wired_grid
                        .filter(|wired| wired.secured())
                        .is_none_or(|bound| {
                            current_wireless_site(api, world, player, self.opened).is_some_and(
                                |access| access.site == self.site && access.wired == Some(bound),
                            )
                        })
                    && self.monitor_route_matches(api, world, player)
                    && self.opened.valid(player, &self.dimension, self.site)
            } else {
                within_reach(player, &self.dimension, self.site)
            }
    }
}

/// How a menu was opened: at its block, or from a bound wireless item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Opened {
    AtBlock,
    WirelessGrid(wireless_energy::Remote),
    WirelessMonitor(wireless_energy::Remote),
    CreativeWirelessGrid(wireless_energy::Remote),
    CreativeWirelessMonitor(wireless_energy::Remote),
}

impl Opened {
    fn wireless(self) -> bool {
        self != Self::AtBlock
    }

    /// The wireless item that opens this view.
    fn item(id: &str, remote: wireless_energy::Remote) -> Option<Self> {
        match id {
            "refinedstorage:wireless_grid" => Some(Self::WirelessGrid(remote)),
            "refinedstorage:wireless_autocrafting_monitor" => Some(Self::WirelessMonitor(remote)),
            "refinedstorage:creative_wireless_grid" => Some(Self::CreativeWirelessGrid(remote)),
            "refinedstorage:creative_wireless_autocrafting_monitor" => {
                Some(Self::CreativeWirelessMonitor(remote))
            }
            _ => None,
        }
    }

    fn monitor(self) -> bool {
        matches!(
            self,
            Self::WirelessMonitor(_) | Self::CreativeWirelessMonitor(_)
        )
    }

    fn label(self) -> &'static str {
        match self {
            Self::WirelessMonitor(_) => "Wireless Autocrafting Monitor",
            Self::CreativeWirelessGrid(_) => "Creative Wireless Grid",
            Self::CreativeWirelessMonitor(_) => "Creative Wireless Autocrafting Monitor",
            _ => "Wireless Grid",
        }
    }

    fn remote(self) -> Option<(wireless_energy::Remote, &'static str)> {
        match self {
            Self::WirelessGrid(remote) => Some((remote, "refinedstorage:wireless_grid")),
            Self::WirelessMonitor(remote) => {
                Some((remote, "refinedstorage:wireless_autocrafting_monitor"))
            }
            Self::CreativeWirelessGrid(remote) => {
                Some((remote, "refinedstorage:creative_wireless_grid"))
            }
            Self::CreativeWirelessMonitor(remote) => Some((
                remote,
                "refinedstorage:creative_wireless_autocrafting_monitor",
            )),
            Self::AtBlock => None,
        }
    }

    fn valid(self, player: &Player<'_>, dimension: &str, site: Pos) -> bool {
        self.valid_with_energy(player, dimension, site, energy::required())
    }

    /// Successful Grid operations can consume the last FE. Keep the screen
    /// open, but revoke access to all network controls until it is active.
    fn discharged(self, player: &Player<'_>, dimension: &str, site: Pos) -> bool {
        matches!(self, Self::WirelessGrid(remote) if !remote.is_opening())
            && energy::required()
            && !self.valid(player, dimension, site)
            && self.valid_with_energy(player, dimension, site, false)
    }

    fn valid_with_energy(
        self,
        player: &Player<'_>,
        dimension: &str,
        site: Pos,
        required: bool,
    ) -> bool {
        let Some((remote, id)) = self.remote() else {
            return true;
        };
        player
            .with_entity_context(|_, entity| {
                wireless_energy::charge(entity, remote, id, dimension, site, required, None)
                    .is_some()
            })
            .unwrap_or(false)
    }

    fn charge(
        self,
        player: &Player<'_>,
        dimension: &str,
        site: Pos,
        cost: wireless_energy::Cost,
    ) -> Option<wireless_energy::Charge> {
        let (remote, id) = self.remote()?;
        player
            .with_entity_context(|_, entity| {
                wireless_energy::charge(
                    entity,
                    remote,
                    id,
                    dimension,
                    site,
                    energy::required(),
                    Some(cost),
                )
            })
            .flatten()
    }
}

struct RefinedStorage;
impl Mod for RefinedStorage {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        moddedmc_api::services::require_host()?;
        grid_preferences::require()?;
        interface::automation::require()?;
        wireless::load_config();
        energy::load_config();
        wireless_energy::require()?;
        let content = content::require()?;
        content.require_extension(WorldExtension::Dimension)?;
        content.require_extension(WorldExtension::ContentEntityTransaction)?;
        content.require_extension(WorldExtension::NeighborSignal)?;
        content.require_block_material()?;
        content.require_native_block_loot()?;
        content.require_content_block_loot()?;
        content.require_sneak_use()?;
        content.require_extension(WorldExtension::ContentEntityReplacement)?;
        let block_item_defaults = release_catalog::require(content)?;
        content.require_extension(WorldExtension::Destroy)?;
        content.require_extension(WorldExtension::PlayerActorBlockDrops)?;
        content.require_extension(WorldExtension::Survival)?;
        content.require_extension(WorldExtension::BlockEntities)?;
        content.require_extension(WorldExtension::JournaledBlockItemPlacementPlan)?;
        let interaction = interaction::require()?;
        interaction.require_extension(InteractionExtension::BlockUse)?;
        interaction.require_extension(InteractionExtension::HandBlockStateTransaction)?;
        interaction.require_extension(InteractionExtension::PlayerWillDestroy)?;
        interaction.require_extension(InteractionExtension::PlayerPlaced)?;
        interaction.require_extension(InteractionExtension::BlockItemPlaced)?;
        interaction.require_extension(InteractionExtension::PlayerBlockPermission)?;
        interaction.require_extension(InteractionExtension::ItemUse)?;
        interaction.require_extension(InteractionExtension::ImmediateItemUse)?;
        interaction.require_extension(InteractionExtension::PreBlockUse)?;
        interaction.require_extension(InteractionExtension::Redstone)?;
        interaction.require_extension(InteractionExtension::BlockAttackStart)?;
        content.require_extension(WorldExtension::CompareState)?;
        let entities = entities::require()?;
        entities.require_extension(EntitiesExtension::Player)?;
        entities.require_extension(EntitiesExtension::PlayerInventory)?;
        entities.require_extension(EntitiesExtension::Movement)?;
        entities.require_extension(EntitiesExtension::Players)?;
        let stacks = stacks::require()?;
        stacks.require_portable_block_entity()?;
        stacks.require_extension(StacksExtension::RegistryId)?;
        stacks.require_extension(StacksExtension::Component)?;
        let crafting = crafting::require()?;
        crafting.require_match_placement()?;
        crafting.require_selected_placement()?;
        let mobs = mobs::require()?;
        mobs.require_extension(MobsExtension::Taming)?;
        let effects = effects::require()?;
        effects.require_game_events()?;
        let _ = EARLY.set(Early {
            content,
            containers: containers::require()?,
            transfers: containers::require_transfers()?,
            mixed_item: containers::require_mixed_item_transfer()?,
            native_inventory: containers::require_native_inventory_transfer()?,
            player_transactions: player_transactions::require()?,
            multi_entity_cas: multi_entity_cas::require()?,
            multi_entity_player: multi_entity_cas::require_player()?,
            block_overflow_give: player_transactions::require_durable_block_overflow_give()?,
            crafting,
            recipe_transfers: moddedmc_api::managed_recipe_transfer::require()?,
            result_actions: inventory_menu::require_result_actions()?,
            catalogue: inventory_menu::require_managed_catalogue()?,
            catalogue_transfer: containers::require_catalogue_transfer()?,
            result_transfer: containers::require_menu_result_transfer()?,
            interaction,
            menus: inventory_menu::require_actions()?,
            cursor: inventory_menu::require_cursor()?,
            stacks,
            text: text_localization::require_stack_text()?,
            localization: text_localization::require()?,
            fluid_registry: fluid_world::require_registry()?,
            fluid_registration: fluid_world::require_registration()?,
            fluid_world: fluid_world::require()?,
            mixed_fluid: fluid_world::require_mixed_transfer()?,
            items: items::require()?,
            item_defaults: items::require_defaults()?,
            block_item_defaults,
            managed: inventory_menu::require_managed()?,
            entities,
            mobs,
            effects,
        });
        Ok(())
    }
    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        grid_preferences::register(reg)?;
        item_storage::register(reg)?;
        let early = *EARLY.get().ok_or(RegistrationError::InvalidDefinition)?;
        blocks::register(early.content, early.block_item_defaults, reg)?;
        interface::automation::register(reg)?;
        early.content.on_content_block_loot(reg, disk::loot)?;
        disk::oversized_block::register(reg)?;
        constructor::drop_output::register(reg)?;
        energy::register_controller_items(early.content, early.interaction, reg)?;
        energy::register()?;
        wireless_energy::publish(reg)?;
        early.crafting.finish_recipes(
            reg,
            &release_finishers::FINISHERS.ids().collect::<Vec<_>>(),
            colors::finish,
        )?;
        for (id, label, carrier) in [
            (
                "refinedstorage:1k_storage_disk",
                "1k Storage Disk",
                "minecraft:music_disc_13",
            ),
            (
                "refinedstorage:4k_storage_disk",
                "4k Storage Disk",
                "minecraft:music_disc_cat",
            ),
            (
                "refinedstorage:16k_storage_disk",
                "16k Storage Disk",
                "minecraft:music_disc_blocks",
            ),
            (
                "refinedstorage:64k_storage_disk",
                "64k Storage Disk",
                "minecraft:music_disc_chirp",
            ),
            (
                "refinedstorage:creative_storage_disk",
                "Creative Storage Disk",
                "minecraft:music_disc_far",
            ),
            (
                "refinedstorage:1k_storage_part",
                "1k Storage Part",
                "minecraft:quartz",
            ),
            (
                "refinedstorage:4k_storage_part",
                "4k Storage Part",
                "minecraft:quartz",
            ),
            (
                "refinedstorage:16k_storage_part",
                "16k Storage Part",
                "minecraft:quartz",
            ),
            (
                "refinedstorage:64k_storage_part",
                "64k Storage Part",
                "minecraft:quartz",
            ),
            (
                "refinedstorage:storage_housing",
                "Storage Housing",
                "minecraft:iron_nugget",
            ),
            (
                "refinedstorage:quartz_enriched_iron",
                "Quartz Enriched Iron",
                "minecraft:iron_ingot",
            ),
            (
                "refinedstorage:quartz_enriched_copper",
                "Quartz Enriched Copper",
                "minecraft:copper_ingot",
            ),
            ("refinedstorage:silicon", "Silicon", "minecraft:quartz"),
            (
                "refinedstorage:processor_binding",
                "Processor Binding",
                "minecraft:slime_ball",
            ),
            (
                "refinedstorage:raw_basic_processor",
                "Raw Basic Processor",
                "minecraft:repeater",
            ),
            (
                "refinedstorage:raw_improved_processor",
                "Raw Improved Processor",
                "minecraft:repeater",
            ),
            (
                "refinedstorage:raw_advanced_processor",
                "Raw Advanced Processor",
                "minecraft:repeater",
            ),
            (
                "refinedstorage:basic_processor",
                "Basic Processor",
                "minecraft:comparator",
            ),
            (
                "refinedstorage:improved_processor",
                "Improved Processor",
                "minecraft:comparator",
            ),
            (
                "refinedstorage:advanced_processor",
                "Advanced Processor",
                "minecraft:comparator",
            ),
            (
                "refinedstorage:construction_core",
                "Construction Core",
                "minecraft:glowstone_dust",
            ),
            (
                "refinedstorage:destruction_core",
                "Destruction Core",
                "minecraft:redstone",
            ),
            ("refinedstorage:upgrade", "Upgrade", "minecraft:repeater"),
            (wrench::ID, "Wrench", "minecraft:iron_ingot"),
            (
                "refinedstorage:speed_upgrade",
                "Speed Upgrade",
                "minecraft:clock",
            ),
            (
                "refinedstorage:stack_upgrade",
                "Stack Upgrade",
                "minecraft:hopper",
            ),
            (regulator::ID, "Regulator Upgrade", "minecraft:comparator"),
            (
                constructor::AUTOCRAFTING_UPGRADE,
                "Autocrafting Upgrade",
                "minecraft:crafting_table",
            ),
            ("refinedstorage:pattern", "Pattern", "minecraft:paper"),
            (bridge::CARD, "Network Card", "minecraft:map"),
            (
                "refinedstorage:wireless_grid",
                "Wireless Grid",
                "minecraft:compass",
            ),
            (
                "refinedstorage:range_upgrade",
                "Range Upgrade",
                "minecraft:repeater",
            ),
            (
                "refinedstorage:creative_range_upgrade",
                "Creative Range Upgrade",
                "minecraft:repeater",
            ),
            (
                "refinedstorage:wireless_autocrafting_monitor",
                "Wireless Autocrafting Monitor",
                "minecraft:compass",
            ),
            (
                "refinedstorage:creative_wireless_grid",
                "Creative Wireless Grid",
                "minecraft:compass",
            ),
            (
                "refinedstorage:creative_wireless_autocrafting_monitor",
                "Creative Wireless Autocrafting Monitor",
                "minecraft:compass",
            ),
            (
                "refinedstorage:silk_touch_upgrade",
                "Silk Touch Upgrade",
                "minecraft:enchanted_book",
            ),
            (
                "refinedstorage:fortune_1_upgrade",
                "Fortune I Upgrade",
                "minecraft:enchanted_book",
            ),
            (
                "refinedstorage:fortune_2_upgrade",
                "Fortune II Upgrade",
                "minecraft:enchanted_book",
            ),
            (
                "refinedstorage:fortune_3_upgrade",
                "Fortune III Upgrade",
                "minecraft:enchanted_book",
            ),
            (
                configuration_card::ID,
                "Configuration Card",
                "minecraft:compass",
            ),
            (security_card::CARD, "Security Card", "minecraft:paper"),
            (
                "refinedstorage:64b_fluid_storage_disk",
                "64B Fluid Storage Disk",
                "minecraft:music_disc_13",
            ),
            (
                "refinedstorage:256b_fluid_storage_disk",
                "256B Fluid Storage Disk",
                "minecraft:music_disc_cat",
            ),
            (
                "refinedstorage:1024b_fluid_storage_disk",
                "1024B Fluid Storage Disk",
                "minecraft:music_disc_blocks",
            ),
            (
                "refinedstorage:4096b_fluid_storage_disk",
                "4096B Fluid Storage Disk",
                "minecraft:music_disc_chirp",
            ),
            (
                "refinedstorage:creative_fluid_storage_disk",
                "Creative Fluid Storage Disk",
                "minecraft:music_disc_far",
            ),
            (
                "refinedstorage:64b_fluid_storage_part",
                "64B Fluid Storage Part",
                "minecraft:quartz",
            ),
            (
                "refinedstorage:256b_fluid_storage_part",
                "256B Fluid Storage Part",
                "minecraft:quartz",
            ),
            (
                "refinedstorage:1024b_fluid_storage_part",
                "1024B Fluid Storage Part",
                "minecraft:quartz",
            ),
            (
                "refinedstorage:4096b_fluid_storage_part",
                "4096B Fluid Storage Part",
                "minecraft:quartz",
            ),
            (
                security_card::FALLBACK,
                "Fallback Security Card",
                "minecraft:paper",
            ),
        ] {
            let item = Item {
                id,
                display_name: label,
                carrier,
                model: if security_card::is_card(id) {
                    "minecraft:item/paper"
                } else if id == bridge::CARD {
                    "minecraft:item/map"
                } else {
                    "minecraft:item/compass"
                },
            };
            if id == configuration_card::ID
                || id == wrench::ID
                || id == bridge::CARD
                || security_card::is_card(id)
                || disk::Tier::from_item(id).is_some_and(disk::Tier::fluid)
                || Opened::item(id, wireless_energy::Remote::default()).is_some()
            {
                let defaults =
                    wireless::item_defaults(carrier).ok_or(RegistrationError::InvalidDefinition)?;
                early.item_defaults.add_item(reg, &item, &defaults)?;
            } else {
                early.items.add_item(reg, &item)?;
            }
        }
        inventory_menu::require_catalogue()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .bind(matrix_menu::valid, grid_search::click)?;
        let kind = early.menus.menus().register(reg, |_change| {})?;
        early.menus.on_action(reg, action)?;
        let matrix_kind = early.managed.register(
            reg,
            matrix_menu::changed,
            action,
            matrix_menu::valid,
            matrix_menu::accepts,
            matrix_menu::route,
        )?;
        let registered_wheel =
            moddedmc_api::native_screen::register_catalogue_wheel(reg, matrix_kind)?;
        moddedmc_api::native_screen::register_catalogue_insert(reg, matrix_kind)?;
        moddedmc_api::native_screen::register_catalogue_preview(reg, matrix_kind)?;
        early.interaction.on_use_block(reg, used)?;
        early
            .interaction
            .on_block_attack_start(reg, storage_monitor::attacked)?;
        early.interaction.on_item_use(reg, use_wireless)?;
        early.interaction.on_pre_use_on_block(reg, use_pre_block)?;
        early
            .interaction
            .on_use_on_block(reg, disk::oversized_block::use_on)?;
        early.interaction.on_use_item(reg, use_immediate_item)?;
        early.interaction.on_player_will_destroy(reg, destroyed)?;
        early
            .interaction
            .on_player_block_permission(reg, security_manager::block_permission)?;
        early
            .interaction
            .on_player_placed(reg, security_manager::placed)?;
        early
            .interaction
            .on_redstone(reg, redstone_signal, redstone_connects)?;
        if early.content.require_replaced().is_ok() {
            early.content.on_replaced(reg, pattern_station::replaced)?;
        }
        let local_provider_ticks = early.content.require_active_entity_tick_end().is_ok();
        if local_provider_ticks {
            early.content.on_active_entity_tick_end(
                reg,
                &["refinedstorage:autocrafter"],
                provider_clock::tick,
            )?;
        }
        early.content.on_tick(reg, tick)?;
        reg.add_command("refinedstorage", "Give a Refined Storage Controller", 0)?;
        RUNTIME
            .set(Runtime {
                content: early.content,
                containers: early.containers,
                transfers: early.transfers,
                mixed_item: early.mixed_item,
                native_inventory: early.native_inventory,
                player_transactions: early.player_transactions,
                multi_entity_cas: early.multi_entity_cas,
                multi_entity_player: early.multi_entity_player,
                block_overflow_give: early.block_overflow_give,
                crafting: early.crafting,
                recipe_transfers: early.recipe_transfers,
                result_actions: early.result_actions,
                catalogue: early.catalogue,
                catalogue_transfer: early.catalogue_transfer,
                result_transfer: early.result_transfer,
                menus: early.menus,
                cursor: early.cursor,
                stacks: early.stacks,
                text: early.text,
                localization: early.localization,
                fluid_registry: early.fluid_registry,
                fluid_registration: early.fluid_registration,
                fluid_world: early.fluid_world,
                mixed_fluid: early.mixed_fluid,
                tags: tags::require().ok(),
                kind,
                managed: early.managed,
                entities: early.entities,
                mobs: early.mobs,
                effects: early.effects,
                matrix_kind,
                registered_wheel,
                local_provider_ticks,
            })
            .map_err(|_| RegistrationError::DuplicateId)?;
        Ok(())
    }
    fn command(&self, _tag: u64, command: moddedmc_api::Command<'_>) -> i32 {
        command.player.map_or(0, |player| {
            i32::from(player.give_block("refinedstorage:controller"))
        })
    }
}

/// The selected input's item tags offered as alternatives, one per catalogue slot.
const ALTERNATIVE_SLOTS: usize = 27;

fn alternative_tags(api: Runtime, input: &Stack) -> Vec<String> {
    let mut tags = api
        .tags
        .and_then(|tags| tags.memberships("item", &input.id))
        .unwrap_or_default();
    tags.truncate(ALTERNATIVE_SLOTS);
    tags
}

/// A menu copy of `item` with a name, or the glint that marks a choice.
fn decorated(item: &Stack, name: Option<&str>, lore: &[String], glint: bool) -> Option<Vec<u8>> {
    let mut nbt = item.key.clone();
    nbt.insert(
        "count".to_owned(),
        fastnbt::Value::Int(i32::try_from(item.count).ok()?),
    );
    let fastnbt::Value::Compound(components) = nbt
        .entry("components".to_owned())
        .or_insert_with(|| fastnbt::Value::Compound(HashMap::new()))
    else {
        return None;
    };
    if let Some(name) = name {
        components.insert(
            "minecraft:custom_name".to_owned(),
            fastnbt::Value::String(name.into()),
        );
    }
    if !lore.is_empty() {
        components.insert(
            "minecraft:lore".to_owned(),
            fastnbt::Value::List(lore.iter().cloned().map(fastnbt::Value::String).collect()),
        );
    }
    if glint {
        components.insert(
            "minecraft:enchantment_glint_override".to_owned(),
            fastnbt::Value::Byte(1),
        );
    }
    fastnbt::to_bytes(&nbt).ok()
}

fn indicator(id: &str) -> Option<Vec<u8>> {
    fastnbt::to_bytes(&HashMap::from([
        ("id".to_owned(), fastnbt::Value::String(id.into())),
        ("count".to_owned(), fastnbt::Value::Int(1)),
    ]))
    .ok()
}

fn storage_controls(
    world: World<'_>,
    site: Pos,
    slots: &mut [Option<Vec<u8>>],
    controls: &mut Vec<Control>,
) -> bool {
    use storage_policy::{Access, Redstone};
    let Some(policy) = storage_policy::load(world, site) else {
        return false;
    };
    for (index, filter) in policy.filters.iter().enumerate() {
        slots[9 + index] = if let Some(fluid) = &policy.fluid_filters[index] {
            let label = format!("Fluid: {}", fluid.id);
            Stack::of(
                fluid_storage::bucket_item(fluid)
                    .as_deref()
                    .unwrap_or("minecraft:bucket"),
            )
            .and_then(|item| decorated(&item, Some(&label), &[], false))
        } else if policy.legacy_bucket(index) {
            filter.as_ref().and_then(|item| {
                decorated(
                    item,
                    Some("Legacy item/fluid bucket ghost (edit to select one type)"),
                    &[],
                    false,
                )
            })
        } else {
            filter.as_ref().map(|filter| filter.raw.clone())
        };
        controls.push(Control {
            slot: (9 + index) as u8,
            tag: STORAGE_REMOVE + index as u64,
        });
    }
    let buttons = [
        (
            36,
            STORAGE_INSERT_UP,
            "minecraft:gold_nugget",
            format!("Insert priority + ({})", policy.insert_priority),
        ),
        (
            37,
            STORAGE_INSERT_DOWN,
            "minecraft:iron_nugget",
            format!("Insert priority - ({})", policy.insert_priority),
        ),
        (
            38,
            STORAGE_EXTRACT_UP,
            "minecraft:gold_nugget",
            format!("Extract priority + ({})", policy.extract_priority),
        ),
        (
            39,
            STORAGE_EXTRACT_DOWN,
            "minecraft:iron_nugget",
            format!("Extract priority - ({})", policy.extract_priority),
        ),
        (
            45,
            STORAGE_FILTER,
            if policy.allowlist {
                "minecraft:lime_dye"
            } else {
                "minecraft:red_dye"
            },
            if policy.allowlist {
                "Allow list"
            } else {
                "Block list"
            }
            .into(),
        ),
        (
            46,
            STORAGE_ACCESS,
            match policy.access {
                Access::Both => "minecraft:chest",
                Access::Insert => "minecraft:hopper",
                Access::Extract => "minecraft:dropper",
            },
            policy.access.name().into(),
        ),
        (
            47,
            STORAGE_FUZZY,
            if policy.fuzzy {
                "minecraft:lime_dye"
            } else {
                "minecraft:gray_dye"
            },
            format!("Fuzzy mode: {}", if policy.fuzzy { "On" } else { "Off" }),
        ),
        (
            48,
            STORAGE_VOID,
            if policy.void_excess && policy.allowlist {
                "minecraft:lava_bucket"
            } else {
                "minecraft:bucket"
            },
            format!(
                "Void excess: {}",
                if policy.void_excess && policy.allowlist {
                    "On (allowed items)"
                } else {
                    "Off"
                }
            ),
        ),
        (
            49,
            STORAGE_REDSTONE,
            match policy.redstone {
                Redstone::Ignore => "minecraft:lever",
                Redstone::High => "minecraft:redstone_torch",
                Redstone::Low => "minecraft:redstone",
            },
            policy.redstone.name().into(),
        ),
        (
            50,
            STORAGE_RESOURCE,
            "minecraft:bucket",
            if policy.fluid_edit {
                "Ghost input: fluid alternative"
            } else {
                "Ghost input: item"
            }
            .into(),
        ),
        (
            53,
            STORAGE_CLEAR,
            "minecraft:barrier",
            "Clear filters".into(),
        ),
    ];
    for (slot, tag, icon, label) in buttons {
        slots[slot] = Stack::of(icon).and_then(|icon| decorated(&icon, Some(&label), &[], false));
        controls.push(Control {
            slot: slot as u8,
            tag,
        });
    }
    true
}

fn storage_action(api: Runtime, ctx: &Action<'_>, site: Pos) -> bool {
    let tag = ctx.tag;
    if !(STORAGE_ACCESS..=STORAGE_RESOURCE).contains(&tag) {
        return false;
    }
    if (STORAGE_REMOVE..STORAGE_REMOVE + storage_policy::SLOTS as u64).contains(&tag) {
        let index = (tag - STORAGE_REMOVE) as usize;
        return cursor_ghost(&api, ctx).is_some_and(|held| {
            storage_policy::update(ctx.world, site, |policy| {
                policy.set_filter(index, held.as_ref())
            })
        });
    }
    storage_policy::update(ctx.world, site, |policy| {
        match tag {
            STORAGE_ACCESS => policy.access = policy.access.next(),
            STORAGE_FILTER => policy.allowlist = !policy.allowlist,
            STORAGE_FUZZY => policy.fuzzy = !policy.fuzzy,
            STORAGE_VOID => policy.void_excess = !policy.void_excess,
            STORAGE_REDSTONE => policy.redstone = policy.redstone.next(),
            STORAGE_INSERT_UP => policy.insert_priority = policy.insert_priority.saturating_add(1),
            STORAGE_INSERT_DOWN => {
                policy.insert_priority = policy.insert_priority.saturating_sub(1)
            }
            STORAGE_EXTRACT_UP => {
                policy.extract_priority = policy.extract_priority.saturating_add(1)
            }
            STORAGE_EXTRACT_DOWN => {
                policy.extract_priority = policy.extract_priority.saturating_sub(1)
            }
            STORAGE_CLEAR => return policy.clear_filters(),
            STORAGE_RESOURCE => policy.fluid_edit = !policy.fluid_edit,
            _ => return false,
        }
        true
    })
}

/// Whether the block still matches what its menu showed. A running Autocrafter
/// rewrites its tasks and lock state every tick, so only its settings count;
/// other menus need the exact NBT.
fn same_view(role: Role, opened: &[u8], now: &[u8]) -> bool {
    // Controller charging does not change the network binding or the contents
    // of a wired/wireless Grid view. All other fields still have to match.
    if role == Role::Controller {
        let settings = |nbt: &[u8]| {
            fastnbt::from_bytes::<HashMap<String, fastnbt::Value>>(nbt)
                .ok()
                .map(|mut root| {
                    root.remove("stored");
                    root.remove("capacity");
                    root
                })
        };
        return settings(opened).is_some() && settings(opened) == settings(now);
    }
    // A Crafting Grid's matrix changes under its open views, which refresh it.
    if role == Role::CraftingGrid {
        let settings = |nbt: &[u8]| {
            fastnbt::from_bytes::<HashMap<String, fastnbt::Value>>(nbt)
                .ok()
                .map(|mut root| {
                    root.remove("refinedstorage_matrix");
                    root.remove("refinedstorage_grid");
                    root
                })
        };
        return settings(opened).is_some() && settings(opened) == settings(now);
    }
    if role == Role::Autocrafter
        && let (Some(opened), Some(now)) =
            (autocrafting::from_nbt(opened), autocrafting::from_nbt(now))
    {
        return opened.same_settings(&now);
    }
    if matches!(role, Role::Constructor | Role::Exporter) {
        let settings = |nbt: &[u8]| {
            fastnbt::from_bytes::<settings::Compound>(nbt)
                .ok()
                .map(|mut root| {
                    if let Some(fastnbt::Value::Compound(config)) =
                        root.get_mut(if role == Role::Constructor {
                            "refinedstorage_constructor"
                        } else {
                            "refinedstorage_port"
                        })
                    {
                        config.remove("index");
                    }
                    root
                })
        };
        return settings(opened).is_some() && settings(opened) == settings(now);
    }
    opened == now
}

fn current_block(api: Runtime, world: World<'_>, at: Pos, role: Role) -> bool {
    let mut state = [content::UNLOADED_STATE];
    world.read(&[at], &mut state)
        && blocks::kind(api.content, state[0]).is_some_and(|(def, _)| def.role == role)
}
fn within_reach(player: &Player<'_>, dim: &str, at: Pos) -> bool {
    if player.dimension() != dim {
        return false;
    }
    let player = player.position();
    let squared = (player.x - f64::from(at.x) - 0.5).powi(2)
        + (player.y - f64::from(at.y) - 0.5).powi(2)
        + (player.z - f64::from(at.z) - 0.5).powi(2);
    squared.is_finite() && squared <= 64.0
}
fn raw_graph(api: Runtime, world: World<'_>, start: Pos) -> Result<Network, network::Error> {
    network::discover_with_bridges(
        |at| loaded_node(api, world, at),
        start,
        &bridge::links(api, world),
    )
}

fn graph(api: Runtime, world: World<'_>, start: Pos) -> Result<Network, network::Error> {
    energy::usable(api, world, raw_graph(api, world, start)?, start)
}

/// A wireless view lives next to the player: usually at its local Controller,
/// or at the particular in-range antenna backed by a paid remote Receiver.
#[derive(Clone, Copy)]
struct WirelessSite {
    site: Pos,
    wired: Option<bridge::WiredGrid>,
}

/// Refined 3.2.1 resolves the item's saved network device in its own world,
/// then requires one live transmitter on that network near the user.
fn wireless_site(
    api: Runtime,
    world: World<'_>,
    player: &Player<'_>,
    anchor: Pos,
    foreign: Option<bridge::WorldKey>,
) -> Option<WirelessSite> {
    if world.dimension_id() != Some(player.dimension()) {
        return None;
    }
    let network = if let Some(foreign) = foreign {
        bridge::local_access_network(api, world, foreign, anchor)
    } else {
        let snapshot = world.entity_snapshot(anchor)?;
        blocks::node(api.content, snapshot.state)?;
        let net = raw_graph(api, world, anchor).ok()?;
        let controller = net.controller;
        energy::usable(api, world, net, controller).ok()
    };
    let player = player.position();
    let player = [player.x, player.y, player.z];
    if let Some(net) = network
        && net.transmitters.into_iter().any(|at| {
            wireless::load(world, at)
                .is_some_and(|transmitter| transmitter.allows_player(world, at, player))
        })
    {
        return Some(WirelessSite {
            site: net.controller,
            wired: None,
        });
    }
    let (site, link) = bridge::receiver_wireless(api, world, foreign?, anchor, player)?;
    Some(WirelessSite {
        site,
        wired: Some(link),
    })
}

/// Keep a recognized but unavailable protected Monitor distinct from an
/// ordinary missing transmitter: only the latter may open an inactive menu.
fn resolve_wireless_site(
    api: Runtime,
    world: World<'_>,
    player: &Player<'_>,
    anchor: Pos,
    foreign: Option<bridge::WorldKey>,
    opened: Opened,
) -> Result<Option<WirelessSite>, ()> {
    if matches!(opened, Opened::WirelessMonitor(_))
        && world.dimension_id() == Some(player.dimension())
        && let Some(foreign) = foreign
    {
        let position = player.position();
        match bridge::secured_monitor_wireless(
            api,
            world,
            foreign,
            anchor,
            [position.x, position.y, position.z],
        ) {
            bridge::SecuredMonitorAccess::Available(site, link) => {
                let access = WirelessSite {
                    site,
                    wired: Some(link),
                };
                return receiver_wireless_item(api, world, access, opened)
                    .then_some(Some(access))
                    .ok_or(());
            }
            bridge::SecuredMonitorAccess::Refused => return Err(()),
            bridge::SecuredMonitorAccess::Missing => {}
        }
    }
    Ok(wireless_site(api, world, player, anchor, foreign)
        .filter(|access| receiver_wireless_item(api, world, *access, opened)))
}

fn current_wireless_site(
    api: Runtime,
    world: World<'_>,
    player: &Player<'_>,
    opened: Opened,
) -> Option<WirelessSite> {
    let (remote, _) = opened.remote()?;
    resolve_wireless_site(api, world, player, remote.anchor?, remote.foreign, opened)
        .ok()
        .flatten()
}

fn receiver_wireless_item(
    api: Runtime,
    world: World<'_>,
    access: WirelessSite,
    opened: Opened,
) -> bool {
    access.wired.is_none_or(|wired| match opened {
        Opened::WirelessMonitor(_) => {
            monitor::receiver_cancel_supported(wired)
                && monitor::with_receiver(api, world, access.site, wired, |_, _, _| Some(()))
                    .is_some()
        }
        Opened::CreativeWirelessMonitor(_) => false,
        _ => !wired.secured() || matches!(opened, Opened::WirelessGrid(_)),
    })
}

/// Visit the network in its authoritative world without changing the world
/// that owns the player's screen and local Grid block.
fn with_grid_network<R>(
    api: Runtime,
    local: World<'_>,
    site: Pos,
    wired: Option<bridge::WiredGrid>,
    visit: impl FnOnce(World<'_>, &Network) -> Option<R>,
) -> Option<R> {
    match wired {
        Some(link) if link.wireless() => bridge::with_receiver_device(
            api,
            local,
            site,
            Role::Wireless,
            Some(link),
            |world, net, _| visit(world, net),
        ),
        Some(link) => bridge::with_wired_grid(api, local, site, Some(link), |world, net, _| {
            visit(world, net)
        }),
        None => {
            let net = graph(api, local, site).ok()?;
            visit(local, &net)
        }
    }
}

fn with_item_grid_network<R>(
    api: Runtime,
    local: World<'_>,
    site: Pos,
    wired: Option<bridge::WiredGrid>,
    relayed: Option<bridge::relayed::Route>,
    visit: impl FnOnce(World<'_>, &Network) -> Option<R>,
) -> Option<R> {
    if let Some(route) = relayed {
        let (net, _) = bridge::relayed::resolve(api, local, site, Some(route))?;
        visit(local, &net)
    } else {
        with_grid_network(api, local, site, wired, visit)
    }
}

fn secured_monitor_permissions(
    api: Runtime,
    world: World<'_>,
    player: &Player<'_>,
    wired: Option<bridge::WiredGrid>,
) -> Option<bool> {
    let link = wired.filter(|link| link.secured_monitor())?;
    Some(
        link.security_witness(api, world, player, &monitor::SECURED_PERMISSIONS)
            .is_some(),
    )
}

fn wireless_access(
    api: Runtime,
    world: World<'_>,
    player: &Player<'_>,
    root: Pos,
    opened: Opened,
) -> bool {
    current_wireless_site(api, world, player, opened).is_some_and(|access| {
        access.site == root
            && secured_monitor_permissions(api, world, player, access.wired).unwrap_or_else(|| {
                security_manager::allowed(
                    api,
                    world,
                    root,
                    player,
                    security_manager::Permission::Open,
                )
            })
    })
}
/// Match each physical container at most once, even if two external storage
/// interfaces face the same barrel.
fn storage_block_tier(api: Runtime, world: World<'_>, at: Pos) -> Option<disk::Tier> {
    let mut state = [content::UNLOADED_STATE];
    if !world.read(&[at], &mut state) {
        return None;
    }
    let (definition, _) = blocks::kind(api.content, state[0])?;
    disk::Tier::from_block(definition.id)
}

fn matching_recipes(
    crafting: Crafting,
    world: World<'_>,
    pattern: &craft::Pattern,
) -> Option<Vec<RecipeMatch>> {
    let choices = crafting.enumerate_recipes(world, 3, 3, &pattern.grid(), 64)?;
    (!choices.truncated && !choices.matches.is_empty()).then_some(choices.matches)
}

fn selected_matching_recipe(
    crafting: Crafting,
    world: World<'_>,
    pattern: &craft::Pattern,
) -> Option<RecipeMatch> {
    let choices = matching_recipes(crafting, world, pattern)?;
    let selected = pattern.selected_recipe(&choices)?;
    // RecipeMatch is a borrowed API payload, not a Clone type. Own only the
    // fields needed after the choices vector is dropped.
    Some(RecipeMatch {
        result: selected.result.clone(),
        id: selected.id.clone(),
        serializer: selected.serializer.clone(),
    })
}

fn unique_recipe(
    crafting: Crafting,
    world: World<'_>,
    pattern: &autocrafting::RecipePattern,
) -> bool {
    selected_matching_recipe(crafting, world, &pattern.grid).is_some_and(|recipe| {
        pattern.matches(&recipe) && pattern.grid.placement(crafting, world, &recipe).is_some()
    })
}

/// Each stored item and its amount: drive disks, Storage Blocks, then the extractable
/// External Storage slots. `visit` returns false to stop. `None` when part of the network
/// can't be read.
fn stored(
    api: Runtime,
    world: World<'_>,
    net: &Network,
    mut visit: impl FnMut(&Stack, u64) -> bool,
) -> Option<()> {
    for target in storage_policy::targets(api, world, net, false)? {
        for item in target.records(world)? {
            if !visit(&item.sample, item.count) {
                return Some(());
            }
        }
    }
    visit_external_stock(
        api,
        world,
        &transfer::external_connections(world, net, false),
        visit,
    )
}

fn visit_external_stock(
    api: Runtime,
    world: World<'_>,
    external: &[(transfer::Endpoint, transfer::External)],
    mut visit: impl FnMut(&Stack, u64) -> bool,
) -> Option<()> {
    for &(external, _) in external {
        let Some(slots) = item_exchange::ExternalSlots::open_readonly(api, world, external) else {
            continue;
        };
        for slot in 0..slots.size {
            if let Some(item) = slots.sample(slot)?
                && !visit(&item, u64::from(item.count))
            {
                return Some(());
            }
        }
    }
    Some(())
}

fn visible_stacks(api: Runtime, world: World<'_>, net: &Network) -> Option<Vec<(Stack, u64)>> {
    let mut result = Vec::new();
    let mut complete = true;
    stored(api, world, net, |sample, count| {
        if result.len() >= 5000 {
            complete = false;
            return false;
        }
        result.push((sample.clone(), count));
        true
    })?;
    complete.then_some(result)
}

/// `RootStorage.get(resource)`: the network's amount of `item`.
fn network_amount(
    api: Runtime,
    world: World<'_>,
    net: &Network,
    item: &Stack,
    fuzzy: bool,
) -> Option<u64> {
    let mut total = 0u64;
    stored(api, world, net, |sample, count| {
        if if fuzzy {
            sample.id == item.id
        } else {
            sample.same_item(item)
        } {
            total = total.saturating_add(count);
        }
        true
    })?;
    Some(total)
}

fn show(player: &Player<'_>, world: World<'_>, site: Pos, page: usize, opened: Opened) -> bool {
    if opened == Opened::AtBlock
        && RUNTIME.get().copied().is_some_and(|api| {
            current_block(api, world, site, Role::Grid)
                && grid_search::deferred::requires_open(api, world, site)
        })
    {
        return grid_search::deferred::open(player, world, site, page);
    }
    show_view(player, world, site, page, opened, ViewMode::Overview)
}

enum ViewMode<'a> {
    Overview,
    Request(autocrafting::Resource, u64),
    ExactRequest(autocrafting::Resource, request::Quantity, request::Browser),
    ProcessingAmount(processing::AmountSlot),
    PatternStation,
    ProviderPriority(provider_priority::Edit),
    Deposit,
    ManagerSearch(&'a str),
    GridSearch(&'a str),
    PatternEdit(&'a str, u64),
    PatternWindow(&'a str, usize, Option<u64>),
}

fn show_view(
    player: &Player<'_>,
    world: World<'_>,
    site: Pos,
    page: usize,
    opened: Opened,
    view: ViewMode<'_>,
) -> bool {
    show_view_scoped(player, world, site, page, opened, view, None)
}

fn show_view_scoped(
    player: &Player<'_>,
    world: World<'_>,
    site: Pos,
    page: usize,
    opened: Opened,
    view: ViewMode<'_>,
    expected_wired: Option<bridge::WiredGrid>,
) -> bool {
    let (query, update) = match &view {
        ViewMode::GridSearch(query) => (*query, None),
        ViewMode::PatternEdit(query, id) => (*query, Some(*id)),
        ViewMode::PatternWindow(query, _, id) => (*query, *id),
        _ => ("", None),
    };
    let mut processing_row = match &view {
        ViewMode::PatternWindow(_, row, _) => *row,
        _ => 0,
    };
    let processing_amount = match &view {
        ViewMode::ProcessingAmount(slot) => Some(*slot),
        _ => None,
    };
    let priority_edit = match &view {
        ViewMode::ProviderPriority(edit) => Some(*edit),
        _ => None,
    };
    let station = matches!(view, ViewMode::PatternStation);
    let mut preview_browser = match &view {
        ViewMode::ExactRequest(_, _, state) => *state,
        _ => request::Browser::default(),
    };
    let (request, deposit, manager_search) = match view {
        ViewMode::Overview
        | ViewMode::GridSearch(_)
        | ViewMode::PatternEdit(_, _)
        | ViewMode::PatternWindow(_, _, _)
        | ViewMode::ProcessingAmount(_)
        | ViewMode::ProviderPriority(_)
        | ViewMode::PatternStation => (None, false, ""),
        ViewMode::Request(key, units) => {
            let Some(amount) = request::Quantity::from_storage(units, key.item().is_none()) else {
                return false;
            };
            (Some((key, amount)), false, "")
        }
        ViewMode::ExactRequest(key, amount, _) => (Some((key, amount)), false, ""),
        ViewMode::Deposit => (None, true, ""),
        ViewMode::ManagerSearch(query) => (None, false, query),
    };
    let Some(api) = RUNTIME.get().copied() else {
        return false;
    };
    let Some(dim) = world.dimension_id() else {
        return false;
    };
    let wireless = if opened.wireless() {
        let Some(access) =
            current_wireless_site(api, world, player, opened).filter(|access| access.site == site)
        else {
            return false;
        };
        Some(access)
    } else {
        if !within_reach(player, dim, site) {
            return false;
        }
        None
    };
    let Some(snapshot) = world.entity_snapshot(site) else {
        return false;
    };
    let Some((definition, _)) = blocks::kind(api.content, snapshot.state) else {
        return false;
    };
    let wireless_wired = wireless.and_then(|access| access.wired);
    if opened.wireless()
        && definition.role != wireless_wired.map_or(Role::Controller, |_| Role::Wireless)
    {
        return false;
    }
    let role = if opened.monitor() {
        Role::Monitor
    } else if wireless_wired.is_some() {
        Role::Controller
    } else {
        definition.role
    };
    let wired_grid = wireless_wired.or_else(|| {
        (matches!(role, Role::Grid | Role::CraftingGrid)
            && opened == Opened::AtBlock
            && matches!(
                raw_graph(api, world, site),
                Err(network::Error::MissingController)
            ))
        .then(|| bridge::with_wired_grid(api, world, site, expected_wired, |_, _, link| Some(link)))
        .flatten()
    });
    if expected_wired.is_some_and(|expected| wired_grid != Some(expected)) {
        return false;
    }
    let relayed_grid = (wired_grid.is_none()
        && role == Role::Grid
        && opened == Opened::AtBlock
        && matches!(
            raw_graph(api, world, site),
            Err(network::Error::MissingController)
        ))
    .then(|| bridge::relayed::resolve(api, world, site, None).map(|(_, route)| route))
    .flatten();
    let protected_monitor = wired_grid.is_some_and(bridge::WiredGrid::secured_monitor);
    if !secured_monitor_permissions(api, world, player, wired_grid)
        .unwrap_or_else(|| security_manager::can_open(api, world, site, definition.role, player))
        || ((wired_grid.is_some() || relayed_grid.is_some())
            && !with_item_grid_network(
                api,
                world,
                site,
                wired_grid,
                relayed_grid,
                |source, net| {
                    Some(
                        security_manager::allowed(
                            api,
                            source,
                            net.controller,
                            player,
                            security_manager::Permission::Open,
                        ) && (!protected_monitor
                            || security_manager::allowed(
                                api,
                                source,
                                net.controller,
                                player,
                                security_manager::Permission::Autocrafting,
                            )),
                    )
                },
            )
            .unwrap_or(false))
    {
        player.action_bar("No permission to open this network device");
        return false;
    }
    if !protected_monitor
        && (role == Role::Monitor || request.is_some())
        && !security_manager::allowed(
            api,
            world,
            site,
            player,
            security_manager::Permission::Autocrafting,
        )
    {
        player.action_bar("No permission for network autocrafting");
        return false;
    }
    if opened.discharged(player, dim, site) {
        return show_inactive_wireless(api, player, world, opened);
    }
    if request.is_none()
        && matches!(
            role,
            Role::Autocrafter
                | Role::AutocrafterManager
                | Role::Grid
                | Role::CraftingGrid
                | Role::StorageMonitor
                | Role::Controller
        )
        && let Ok(net) = graph(api, world, site)
    {
        fluid_processing::warm(api, world, &net);
    }
    let mut slots = vec![None; MENU_SLOTS];
    let mut controls = Vec::<Control>::new();
    let mut live_start = None;
    let mut preview_graph = None;
    let mut grid = None;
    let mut tasks = Vec::new();
    let mut monitor_selected = None;
    let mut shown_matrix = None;
    let mut shown_deposit = None;
    let mut shown_manager = None;
    let mut interface_access = None;
    let mut page = page;
    let mut processing_input = None;
    let mut bridge_status = None;
    let title = match role {
        Role::PatternGrid if station && opened == Opened::AtBlock => {
            let Some(access) = pattern_station::render(&snapshot.nbt, &mut slots, &mut controls)
            else {
                return false;
            };
            interface_access = Some(access);
            "Pattern Grid - pattern inventory".into()
        }
        Role::Autocrafter | Role::External if priority_edit.is_some() => {
            let Some(edit) = priority_edit.filter(|p| {
                opened == Opened::AtBlock && p.for_role(role) && p.current(&snapshot.nbt)
            }) else {
                return false;
            };
            edit.render(&mut slots, &mut controls);
            processing_input = Some(edit.draft.to_string());
            format!("{}: {}", edit.title(), edit.draft)
        }
        _ if processing_amount.is_some() => {
            let Some((label, initial)) = processing_amount.and_then(|slot| {
                (role == Role::PatternGrid && opened == Opened::AtBlock).then_some(())?;
                slot.render(api, &snapshot.nbt, &mut slots, &mut controls)
            }) else {
                return false;
            };
            processing_input = Some(initial);
            label
        }
        Role::Controller if deposit && opened.wireless() && !opened.monitor() => {
            let Some((remote, _)) = opened.remote() else {
                return false;
            };
            let Some(inventory) = player.with_entity_context(|_, entity| {
                (0..36)
                    .map(|slot| {
                        if slot == remote.slot {
                            return None;
                        }
                        entity
                            .player_inventory_stack(slot)
                            .as_deref()
                            .and_then(Stack::parse)
                    })
                    .collect::<Vec<_>>()
            }) else {
                return false;
            };
            for (slot, item) in inventory.iter().enumerate() {
                if let Some(item) = item {
                    slots[slot] = Some(item.raw.clone());
                    controls.push(Control {
                        slot: slot as u8,
                        tag: WIRELESS_DEPOSIT_SLOT + slot as u64,
                    });
                }
            }
            slots[45] = Stack::of("minecraft:arrow")
                .and_then(|icon| decorated(&icon, Some("Back to Grid"), &[], false));
            controls.push(Control {
                slot: 45,
                tag: WIRELESS_DEPOSIT_BACK,
            });
            shown_deposit = Some(inventory);
            format!("{} - Deposit inventory", opened.label())
        }
        _ if request.is_some() => {
            let Some((resource, amount)) = &request else {
                return false;
            };
            let Some(built) =
                request::with_owner(api, world, site, player, wired_grid, |source, owner| {
                    request::build(
                        api,
                        source,
                        owner,
                        (resource, *amount),
                        &mut preview_browser,
                        &mut slots,
                        &mut controls,
                    )
                })
            else {
                return false;
            };
            if moddedmc_api::native_screen::live_preview_available(player) {
                let can_start = controls.iter().any(|c| c.tag == request::START);
                if !can_start {
                    controls.push(request::start_control());
                }
                live_start = Some(can_start);
            }
            preview_graph = built.graph;
            built.title
        }
        Role::SecurityManager => {
            let Some(title) = security_manager::render(world, site, &mut slots, &mut controls)
            else {
                return false;
            };
            title
        }
        Role::Relay => {
            let Some(title) =
                relay::render(world, site, definition.label, &mut slots, &mut controls)
            else {
                return false;
            };
            title
        }
        Role::NetworkTransmitter => {
            let Some(message) = bridge::render(api, world, site, &mut slots, &mut controls) else {
                return false;
            };
            bridge_status = Some(message);
            "Network Transmitter".into()
        }
        Role::NetworkReceiver => return false,
        Role::Interface => {
            let Some(access) = interface::menu::render(&snapshot.nbt, &mut slots, &mut controls)
            else {
                return false;
            };
            interface_access = Some(access);
            "Interface".to_owned()
        }
        Role::DiskInterface => {
            let Some(title) = disk_interface::render(world, site, &mut slots, &mut controls) else {
                return false;
            };
            title
        }
        Role::Drive => {
            let Some(storage) = disk::load(world, site) else {
                return false;
            };
            for (index, disk) in storage.disks.iter().enumerate() {
                if let Some(disk) = disk {
                    // The menu only needs the disk tier icon. Serializing the
                    // entire on-disk contents into a display stack can exceed
                    // the host's per-slot item NBT bound for a full disk.
                    slots[index] = indicator(disk.tier.item());
                    controls.push(Control {
                        slot: index as u8,
                        tag: EJECT_DISK + index as u64,
                    });
                }
            }
            if !storage_controls(world, site, &mut slots, &mut controls) {
                return false;
            }
            let item_label = format!(
                "Disk Drive - {} / {} items",
                storage.used(),
                if storage.capacity() == u64::MAX {
                    "Unlimited".to_string()
                } else {
                    storage.capacity().to_string()
                }
            );
            if storage.fluid_capacity() > 0 {
                format!(
                    "{item_label}, {} / {} mB",
                    storage.fluid_used(),
                    if storage.fluid_capacity() == u64::MAX {
                        "Unlimited".into()
                    } else {
                        storage.fluid_capacity().to_string()
                    }
                )
            } else {
                item_label
            }
        }
        Role::Storage => {
            let Some(tier) = disk::Tier::from_block(definition.id) else {
                return false;
            };
            let Some(storage) = disk::load_block(world, site, tier) else {
                return false;
            };
            if !storage_controls(world, site, &mut slots, &mut controls) {
                return false;
            }
            format!(
                "Storage Block - {} / {} {}",
                storage.used(),
                tier.capacity_label(),
                if tier.fluid() { "mB" } else { "items" }
            )
        }
        Role::Importer | Role::Exporter => {
            let Some(policy) = transfer::load(world, site, role == Role::Exporter) else {
                return false;
            };
            for (index, item) in policy.filters.iter().enumerate() {
                slots[index] = if let Some(fluid) = &policy.fluid_filters[index] {
                    let name = format!("Fluid: {}", fluid.id);
                    let icon = fluid_storage::bucket_item(fluid);
                    Stack::of(icon.as_deref().unwrap_or("minecraft:bucket"))
                        .and_then(|icon| decorated(&icon, Some(&name), &[], false))
                } else {
                    item.as_ref().and_then(|item| item.with_count(1))
                };
                controls.push(Control {
                    slot: index as u8,
                    tag: REMOVE_FILTER + index as u64,
                });
            }
            for (index, upgrade) in policy.upgrades.iter().enumerate() {
                let slot = 18 + index;
                slots[slot] = Some(upgrade.raw.clone());
                controls.push(Control {
                    slot: slot as u8,
                    tag: REMOVE_UPGRADE + index as u64,
                });
            }
            slots[45] = indicator(if policy.allowlist {
                "minecraft:lime_dye"
            } else {
                "minecraft:red_dye"
            });
            slots[49] = indicator(policy.redstone.icon());
            slots[51] = Stack::of(if policy.fuzzy {
                "minecraft:lime_dye"
            } else {
                "minecraft:gray_dye"
            })
            .and_then(|icon| {
                decorated(
                    &icon,
                    Some(if policy.fuzzy {
                        "Fuzzy mode: On"
                    } else {
                        "Fuzzy mode: Off"
                    }),
                    &[],
                    false,
                )
            });
            slots[53] = indicator("minecraft:barrier");
            if role == Role::Exporter {
                export_status::render(world, site, snapshot.incarnation, &policy, &mut slots);
                slots[47] = Stack::of("minecraft:clock")
                    .and_then(|icon| decorated(&icon, Some(policy.scheduling.name()), &[], false));
                controls.push(Control {
                    slot: 47,
                    tag: PORT_SCHEDULE,
                });
            }
            slots[48] = Stack::of(if policy.fluid_edit {
                "minecraft:water_bucket"
            } else {
                "minecraft:bucket"
            })
            .and_then(|icon| {
                decorated(
                    &icon,
                    Some(if policy.fluid_edit {
                        "Ghost input: Fluid"
                    } else {
                        "Ghost input: Item"
                    }),
                    &[],
                    false,
                )
            });
            controls.push(Control {
                slot: 48,
                tag: PORT_RESOURCE,
            });
            controls.extend([
                Control {
                    slot: 45,
                    tag: PORT_TOGGLE,
                },
                Control {
                    slot: 49,
                    tag: PORT_POWER,
                },
                Control {
                    slot: 51,
                    tag: PORT_FUZZY,
                },
                Control {
                    slot: 53,
                    tag: PORT_CLEAR,
                },
            ]);
            let rate = u64::from(policy.rate());
            let amount = if policy.fluid_edit {
                format!("{} mB", rate * fluid_storage::BUCKET)
            } else {
                format!("{rate} items")
            };
            let rule = if policy.allowlist { "Allow" } else { "Deny" };
            format!(
                "{} - {rule} - {amount}/{}t",
                definition.label,
                policy.work_tick_rate()
            )
        }
        Role::Wireless => {
            let Some(transmitter) = wireless::load(world, site) else {
                return false;
            };
            for (index, upgrade) in transmitter.upgrades.iter().enumerate() {
                let slot = 18 + index;
                slots[slot] = Some(upgrade.raw.clone());
                controls.push(Control {
                    slot: slot as u8,
                    tag: REMOVE_UPGRADE + index as u64,
                });
            }
            slots[49] = Stack::of(transmitter.redstone.icon())
                .and_then(|icon| decorated(&icon, Some(transmitter.redstone.name()), &[], false));
            controls.push(Control {
                slot: 49,
                tag: PORT_POWER,
            });
            if transmitter.enabled(world, site) {
                format!("Wireless Transmitter - {} blocks", transmitter.range())
            } else {
                "Wireless Transmitter - Inactive".to_owned()
            }
        }
        Role::StorageMonitor => {
            let Some(config) = storage_monitor::load(world, site) else {
                return false;
            };
            if let Some(resource) = &config.fluid {
                let name = format!("Fluid: {}", resource.id);
                slots[0] = Stack::of(
                    fluid_storage::bucket_item(resource)
                        .as_deref()
                        .unwrap_or("minecraft:bucket"),
                )
                .and_then(|icon| decorated(&icon, Some(&name), &[], false));
            } else if let Some(filter) = &config.filter {
                slots[0] = filter.with_count(1);
            }
            controls.push(Control {
                slot: 0,
                tag: REMOVE_FILTER,
            });
            let amount = config.amount(api, world, site).map(|amount| {
                if config.fluid.is_some() {
                    format!("{amount} mB")
                } else {
                    amount.to_string()
                }
            });
            for (slot, tag, icon, label) in [
                (
                    45,
                    storage_monitor::WITHDRAW_STACK,
                    "minecraft:chest",
                    "Withdraw a stack",
                ),
                (
                    46,
                    storage_monitor::WITHDRAW_ONE,
                    "minecraft:hopper",
                    "Withdraw one",
                ),
                (
                    47,
                    storage_monitor::RESOURCE_TYPE,
                    "minecraft:bucket",
                    if config.fluid_edit {
                        "Ghost input: fluid alternative"
                    } else {
                        "Ghost input: item"
                    },
                ),
                (
                    49,
                    storage_monitor::REDSTONE,
                    config.redstone.icon(),
                    config.redstone.name(),
                ),
                (
                    51,
                    storage_monitor::FUZZY,
                    if config.fuzzy {
                        "minecraft:lime_dye"
                    } else {
                        "minecraft:gray_dye"
                    },
                    if config.fuzzy {
                        "Fuzzy display: On"
                    } else {
                        "Fuzzy display: Off"
                    },
                ),
            ] {
                slots[slot] =
                    Stack::of(icon).and_then(|icon| decorated(&icon, Some(label), &[], false));
                controls.push(Control {
                    slot: slot as u8,
                    tag,
                });
            }
            format!(
                "Storage Monitor - {}",
                amount.unwrap_or_else(|| "No count".to_owned())
            )
        }
        Role::Detector => {
            let Some(config) = detector::load(world, site) else {
                return false;
            };
            if let Some(resource) = &config.fluid {
                let label = format!("Fluid: {}", resource.id);
                slots[0] = Stack::of(
                    fluid_storage::bucket_item(resource)
                        .as_deref()
                        .unwrap_or("minecraft:bucket"),
                )
                .and_then(|item| decorated(&item, Some(&label), &[], false));
            } else if let Some(filter) = &config.filter {
                slots[0] = filter.with_count(1);
            }
            controls.push(Control {
                slot: 0,
                tag: REMOVE_FILTER,
            });
            slots[45] = Stack::of("minecraft:comparator")
                .and_then(|icon| decorated(&icon, Some(config.mode.name()), &[], false));
            controls.push(Control {
                slot: 45,
                tag: DETECTOR_MODE,
            });
            slots[46] = Stack::of(if config.fuzzy {
                "minecraft:lime_dye"
            } else {
                "minecraft:gray_dye"
            })
            .and_then(|icon| {
                decorated(
                    &icon,
                    Some(if config.fuzzy {
                        "Fuzzy mode: On"
                    } else {
                        "Fuzzy mode: Off"
                    }),
                    &[],
                    false,
                )
            });
            controls.push(Control {
                slot: 46,
                tag: DETECTOR_FUZZY,
            });
            for (index, step) in detector::STEPS.iter().enumerate() {
                let slot = 47 + index;
                let icon = if *step < 0 {
                    "minecraft:red_stained_glass_pane"
                } else {
                    "minecraft:lime_stained_glass_pane"
                };
                slots[slot] = Stack::of(icon)
                    .and_then(|icon| decorated(&icon, Some(&format!("{step:+}")), &[], false));
                controls.push(Control {
                    slot: slot as u8,
                    tag: DETECTOR_STEP + index as u64,
                });
            }
            for (index, step) in detector::DECIMAL_STEPS.iter().enumerate() {
                let slot = 36 + index;
                let icon = if *step < 0 {
                    "minecraft:red_stained_glass_pane"
                } else {
                    "minecraft:lime_stained_glass_pane"
                };
                let label = format!("{:+.3}", *step as f64 / 1000.0);
                slots[slot] =
                    Stack::of(icon).and_then(|icon| decorated(&icon, Some(&label), &[], false));
                controls.push(Control {
                    slot: slot as u8,
                    tag: DETECTOR_DECIMAL_STEP + index as u64,
                });
            }
            slots[53] = Stack::of("minecraft:bucket").and_then(|icon| {
                decorated(
                    &icon,
                    Some(if config.fluid_edit {
                        "Ghost input: fluid alternative"
                    } else {
                        "Ghost input: item"
                    }),
                    &[],
                    false,
                )
            });
            controls.push(Control {
                slot: 53,
                tag: DETECTOR_RESOURCE,
            });
            format!(
                "{} - {} {}{}",
                definition.label,
                config.mode.name(),
                config.display_amount(),
                if config.fluid.is_some() { " B" } else { "" }
            )
        }
        Role::Constructor => {
            let Some(title) = constructor::render(world, site, &mut slots, &mut controls) else {
                return false;
            };
            title
        }
        Role::Destructor => {
            let Some(config) = destructor::load(world, site) else {
                return false;
            };
            for (index, item) in config.filters.iter().enumerate() {
                slots[index] = if let Some(fluid) = &config.fluid_filters[index] {
                    let label = format!("Fluid: {}", fluid.id);
                    let icon = fluid_storage::bucket_item(fluid);
                    Stack::of(icon.as_deref().unwrap_or("minecraft:bucket"))
                        .and_then(|item| decorated(&item, Some(&label), &[], false))
                } else {
                    item.as_ref().and_then(|item| item.with_count(1))
                };
                controls.push(Control {
                    slot: index as u8,
                    tag: REMOVE_FILTER + index as u64,
                });
            }
            for (index, upgrade) in config.upgrades.iter().enumerate() {
                let slot = 18 + index;
                slots[slot] = Some(upgrade.raw.clone());
                controls.push(Control {
                    slot: slot as u8,
                    tag: REMOVE_UPGRADE + index as u64,
                });
            }
            slots[45] = indicator(if config.allowlist {
                "minecraft:lime_dye"
            } else {
                "minecraft:red_dye"
            });
            slots[47] = indicator(if config.pickup {
                "minecraft:hopper"
            } else {
                "minecraft:gray_dye"
            });
            slots[49] = indicator(config.redstone.icon());
            slots[51] = Stack::of(if config.fluid_edit {
                "minecraft:water_bucket"
            } else {
                "minecraft:iron_ingot"
            })
            .and_then(|item| {
                decorated(
                    &item,
                    Some(if config.fluid_edit {
                        "Filter resource: Fluid"
                    } else {
                        "Filter resource: Item"
                    }),
                    &[],
                    false,
                )
            });
            slots[53] = indicator("minecraft:barrier");
            controls.extend([
                Control {
                    slot: 45,
                    tag: PORT_TOGGLE,
                },
                Control {
                    slot: 47,
                    tag: DESTRUCTOR_PICKUP,
                },
                Control {
                    slot: 49,
                    tag: PORT_POWER,
                },
                Control {
                    slot: 51,
                    tag: DESTRUCTOR_RESOURCE,
                },
                Control {
                    slot: 53,
                    tag: PORT_CLEAR,
                },
            ]);
            format!(
                "{} - {}{}",
                definition.label,
                if config.allowlist { "Allow" } else { "Deny" },
                if config.pickup {
                    " - Picks up items"
                } else {
                    ""
                }
            )
        }
        Role::External => {
            let Some(policy) = transfer::load_external(world, site) else {
                return false;
            };
            for (index, item) in policy.filters.iter().enumerate() {
                slots[index] = item
                    .as_ref()
                    .and_then(|item| item.with_count(1))
                    .or_else(|| {
                        let bucket =
                            fluid_storage::bucket_item(policy.fluid_filters[index].as_ref()?)?;
                        Stack::of(&bucket).map(|stack| stack.raw)
                    });
                controls.push(Control {
                    slot: index as u8,
                    tag: REMOVE_FILTER + index as u64,
                });
            }
            slots[45] = indicator(if policy.allowlist {
                "minecraft:lime_dye"
            } else {
                "minecraft:red_dye"
            });
            slots[46] = indicator(if policy.can_insert {
                "minecraft:hopper"
            } else {
                "minecraft:barrier"
            });
            slots[47] = indicator(if policy.can_extract {
                "minecraft:dropper"
            } else {
                "minecraft:barrier"
            });
            slots[48] = indicator("minecraft:gold_nugget");
            slots[49] = indicator("minecraft:iron_nugget");
            slots[50] = indicator(policy.redstone.icon());
            slots[51] = Stack::of(if policy.fuzzy {
                "minecraft:lime_dye"
            } else {
                "minecraft:gray_dye"
            })
            .and_then(|icon| {
                decorated(
                    &icon,
                    Some(if policy.fuzzy {
                        "Fuzzy mode: On"
                    } else {
                        "Fuzzy mode: Off"
                    }),
                    &[],
                    false,
                )
            });
            slots[52] = Stack::of(if policy.fluid_edit {
                "minecraft:water_bucket"
            } else {
                "minecraft:iron_ingot"
            })
            .and_then(|icon| {
                let label = if policy.fluid_edit {
                    "Filter resource: Fluid"
                } else {
                    "Filter resource: Item"
                };
                decorated(&icon, Some(label), &[], false)
            });
            slots[53] = indicator("minecraft:barrier");
            provider_priority::external_buttons(&policy, &mut slots, &mut controls);
            controls.extend([
                Control {
                    slot: 45,
                    tag: EXTERNAL_ALLOW,
                },
                Control {
                    slot: 46,
                    tag: EXTERNAL_INSERT,
                },
                Control {
                    slot: 47,
                    tag: EXTERNAL_EXTRACT,
                },
                Control {
                    slot: 48,
                    tag: EXTERNAL_PRIORITY_UP,
                },
                Control {
                    slot: 49,
                    tag: EXTERNAL_PRIORITY_DOWN,
                },
                Control {
                    slot: 50,
                    tag: EXTERNAL_POWER,
                },
                Control {
                    slot: 51,
                    tag: EXTERNAL_FUZZY,
                },
                Control {
                    slot: 52,
                    tag: EXTERNAL_RESOURCE,
                },
                Control {
                    slot: 53,
                    tag: EXTERNAL_CLEAR,
                },
            ]);
            let priorities = if policy.insert_priority == policy.extract_priority {
                format!("P{}", policy.insert_priority)
            } else {
                format!(
                    "In P{} / Out P{}",
                    policy.insert_priority, policy.extract_priority
                )
            };
            format!(
                "External Storage {} / {} / {} / {}",
                priorities,
                if policy.can_insert { "In" } else { "No In" },
                if policy.can_extract { "Out" } else { "No Out" },
                policy.redstone.name(),
            )
        }
        Role::AutocrafterManager => {
            let Some(projection) = manager::render(
                api,
                world,
                site,
                player,
                (page, manager_search),
                &mut slots,
                &mut controls,
            ) else {
                return false;
            };
            page = projection.number;
            shown_manager = projection.target;
            projection.title
        }
        Role::Autocrafter => {
            let Some(state) = autocrafting::load(world, site) else {
                return false;
            };
            let (root, chain) = network::chain_status(|at| loaded_node(api, world, at), site);
            let (status, detail, chain_icon) = match chain {
                network::ChainStatus::Independent => (
                    "Not chained",
                    "If another autocrafter is facing this one, they'll form a chain, allowing you to have more patterns going into a single machine.",
                    "minecraft:iron_nugget",
                ),
                network::ChainStatus::Head => (
                    "Chained",
                    "This autocrafter is the head of the chain.",
                    "minecraft:lead",
                ),
                network::ChainStatus::Member => (
                    "Chained",
                    "This autocrafter is part of a chain.",
                    "minecraft:lead",
                ),
                network::ChainStatus::Unresolved => (
                    "Unresolved chain",
                    "The machine-side autocrafter could not be resolved.",
                    "minecraft:barrier",
                ),
            };
            provider_priority::side_button(state.priority, &mut slots, &mut controls);
            slots[50] = Stack::of(chain_icon)
                .and_then(|icon| decorated(&icon, Some(status), &[detail.to_owned()], false));
            slots[51] = Stack::of("minecraft:spyglass").and_then(|icon| {
                decorated(
                    &icon,
                    Some(if state.hidden_from_manager {
                        "Hidden from Autocrafter Manager"
                    } else {
                        "Visible to Autocrafter Manager"
                    }),
                    &[],
                    false,
                )
            });
            controls.push(Control {
                slot: 51,
                tag: AUTO_MANAGER_VISIBLE,
            });
            slots[53] = indicator(state.redstone.icon());
            controls.push(Control {
                slot: 53,
                tag: AUTO_POWER,
            });
            // The lock mode's button, glinting while the Autocrafter is locked.
            let icon = match state.lock_mode {
                autocrafting::LockMode::Never => "minecraft:tripwire_hook",
                autocrafting::LockMode::UntilRedstonePulseReceived => "minecraft:repeater",
                autocrafting::LockMode::UntilConnectedMachineIsEmpty => "minecraft:hopper",
                autocrafting::LockMode::UntilAllOutputsAreReceived => "minecraft:chest",
                autocrafting::LockMode::UntilHighRedstoneSignal => "minecraft:redstone_block",
                autocrafting::LockMode::UntilLowRedstoneSignal => "minecraft:redstone",
            };
            if matches!(
                chain,
                network::ChainStatus::Independent | network::ChainStatus::Head
            ) {
                slots[52] = Stack::of(icon).and_then(|icon| {
                    decorated(&icon, Some(state.lock_mode.name()), &[], state.locked)
                });
                controls.push(Control {
                    slot: 52,
                    tag: AUTO_LOCK_MODE,
                });
            }
            for (slot, upgrade) in state.upgrades.iter().enumerate() {
                slots[45 + slot] = Some(upgrade.raw.clone());
                controls.push(Control {
                    slot: 45 + slot as u8,
                    tag: AUTO_REMOVE_UPGRADE + slot as u64,
                });
            }
            for (index, pattern) in state.patterns.iter().enumerate() {
                let Some((result, amount)) = pattern.result_resource() else {
                    continue;
                };
                let tasks = state.tasks_for(&result);
                slots[index] = result.icon(amount).map(|icon| icon.raw);
                slots[18 + index] = indicator(if tasks > 0 {
                    "minecraft:clock"
                } else {
                    "minecraft:barrier"
                });
                controls.push(Control {
                    slot: index as u8,
                    tag: AUTO_QUEUE + index as u64,
                });
                controls.push(Control {
                    slot: (18 + index) as u8,
                    tag: AUTO_EJECT + index as u64,
                });
                if tasks > 0 {
                    slots[27 + index] = indicator("minecraft:red_dye");
                    controls.push(Control {
                        slot: (27 + index) as u8,
                        tag: AUTO_DEQUEUE + index as u64,
                    });
                }
            }
            format!(
                "{} - {} / {} patterns / {} tasks / {}",
                autocrafter_name(api, world, root, chain),
                status,
                state.patterns.len(),
                state.tasks.len(),
                state.redstone.name()
            )
        }
        Role::Controller if !opened.wireless() => {
            let Some((stored, capacity)) = energy::status(api, world, site) else {
                return false;
            };
            let (icon, label) = if definition.base() == "refinedstorage:creative_controller" {
                ("minecraft:netherite_block", "Unlimited FE".to_owned())
            } else {
                ("minecraft:redstone", format!("{stored} / {capacity} FE"))
            };
            slots[22] = Stack::of(icon).and_then(|item| decorated(&item, Some(&label), &[], false));
            format!("{} - {label}", definition.label)
        }
        Role::Grid | Role::CraftingGrid | Role::PatternGrid | Role::Controller => {
            let preferences = grid_preferences::get(world, player);
            let scope = if let Some(link) = wireless_wired {
                grid_search::StockScope::PaidWireless(link)
            } else if let Some(link) = wired_grid {
                grid_search::StockScope::Receiver(link)
            } else if let Some(route) = relayed_grid {
                grid_search::StockScope::Relayed(route)
            } else if role == Role::Grid && opened == Opened::AtBlock {
                grid_search::StockScope::Source
            } else {
                grid_search::StockScope::Local
            };
            if relayed_grid.is_none()
                && (matches!(role, Role::Grid | Role::CraftingGrid)
                    || (role == Role::Controller
                        && opened.wireless()
                        && (wireless_wired.is_none()
                            || fluid_storage::charged_receiver_available(opened, wireless_wired))))
            {
                // The crafting matrix uses slots 36..44 and its stack-craft
                // control owns 48. Reserve the last catalogue cell instead.
                let fluid_slot = if role == Role::CraftingGrid { 34 } else { 48 };
                slots[fluid_slot] = Stack::of("minecraft:water_bucket")
                    .and_then(|icon| decorated(&icon, Some("Fluid storage"), &[], false));
                controls.push(Control {
                    slot: fluid_slot as u8,
                    tag: fluid_storage::OPEN,
                });
            }
            let Some((requests, serial)) = with_item_grid_network(
                api,
                world,
                site,
                wired_grid,
                relayed_grid,
                |source, net| grid_search::resources(api, source, net, preferences, query, scope),
            ) else {
                return false;
            };
            grid_preferences::buttons(preferences, &mut slots, &mut controls, [50, 51, 52]);
            if opened.wireless() && wireless_wired.is_none() {
                slots[49] = Stack::of("minecraft:hopper")
                    .and_then(|icon| decorated(&icon, Some("Deposit from inventory"), &[], false));
                controls.push(Control {
                    slot: 49,
                    tag: WIRELESS_DEPOSIT,
                });
            }
            let processing_editor = if role == Role::PatternGrid {
                let Some(editor) = processing::load_editor(world, site) else {
                    return false;
                };
                Some(editor)
            } else {
                None
            };
            let pattern_type = if role == Role::PatternGrid {
                let Some(pattern_type) = pattern_type(world, site) else {
                    return false;
                };
                pattern_type
            } else {
                special::PatternType::Crafting
            };
            let processing_mode = pattern_type == special::PatternType::Processing;
            let editor_mode = pattern_type != special::PatternType::Crafting;
            let per_page = per_page(role, pattern_type);
            // The selected input's tags take the catalogue's place.
            let alternatives_open = processing_editor
                .as_ref()
                .is_some_and(|editor| editor.enabled && editor.selected.is_some());
            if role == Role::PatternGrid && !alternatives_open {
                pattern_station::entrance(
                    if editor_mode { 18 + per_page } else { per_page },
                    &mut slots,
                    &mut controls,
                );
            }
            let (count, total_pages) = if alternatives_open {
                page = 0;
                (requests.len(), 1)
            } else {
                let mut panel = grid_search::Grid::new(
                    preferences,
                    if editor_mode { 18 } else { 0 },
                    per_page,
                    scope,
                    &mut controls,
                );
                panel.serial = serial;
                let counts = panel.draw(requests, query, &mut page, &mut slots);
                grid = Some(panel);
                counts
            };
            if processing_mode {
                let Some(editor) = processing_editor.as_ref() else {
                    return false;
                };
                let maximum = editor.pattern.last_row();
                processing_row = processing_row.min(maximum);
                if let Some(selected) = editor.selected
                    && !(processing_row * 3..processing_row * 3 + processing::WINDOW)
                        .contains(&selected)
                {
                    processing_row = (selected / 3).min(maximum);
                }
                let row_start = processing_row * 3;
                let range =
                    row_start..(row_start + processing::WINDOW).min(editor.pattern.inputs.len());
                for (index, item) in editor.pattern.inputs[range.clone()].iter().enumerate() {
                    slots[index] = item
                        .as_ref()
                        .and_then(|item| item.icon(api))
                        .and_then(|item| {
                            if editor.selected == Some(row_start + index) {
                                decorated(&item, None, &[], true)
                            } else {
                                Some(item.raw)
                            }
                        });
                    controls.push(Control {
                        slot: index as u8,
                        tag: PROCESSING_INPUT_SELECT + index as u64,
                    });
                }
                for (index, item) in editor.pattern.outputs[range].iter().enumerate() {
                    slots[9 + index] = item
                        .as_ref()
                        .and_then(|item| item.icon(api))
                        .map(|item| item.raw);
                    controls.push(Control {
                        slot: (9 + index) as u8,
                        tag: PROCESSING_OUTPUT_SELECT + index as u64,
                    });
                }
                if !alternatives_open {
                    for (slot, tag, enabled, label) in [
                        (
                            42,
                            PROCESSING_ROW_UP,
                            processing_row > 0,
                            "Previous pattern row",
                        ),
                        (
                            43,
                            PROCESSING_ROW_DOWN,
                            processing_row < maximum,
                            "Next pattern row",
                        ),
                    ] {
                        controls.push(Control { slot, tag });
                        if enabled {
                            slots[usize::from(slot)] = Stack::of("minecraft:arrow")
                                .and_then(|icon| decorated(&icon, Some(label), &[], false));
                        }
                    }
                    slots[44] = Stack::of(if editor.sample_fluid {
                        "minecraft:water_bucket"
                    } else {
                        "minecraft:bucket"
                    })
                    .and_then(|icon| {
                        decorated(
                            &icon,
                            Some(if editor.sample_fluid {
                                "Sample fluid"
                            } else {
                                "Sample item"
                            }),
                            &[],
                            false,
                        )
                    });
                    controls.push(Control {
                        slot: 44,
                        tag: PROCESSING_SAMPLE_TYPE,
                    });
                }
                slots[46] = indicator("minecraft:barrier");
                slots[47] = indicator("minecraft:barrier");
                slots[48] = indicator("minecraft:crafting_table");
                slots[49] = indicator("minecraft:name_tag");
                if alternatives_open
                    && let Some(index) = editor.selected
                    && let Some(input) = editor.pattern.inputs[index]
                        .as_ref()
                        .and_then(processing::Sample::item)
                {
                    let allowed = &editor.pattern.alternatives[index];
                    for (n, tag) in alternative_tags(api, input).iter().enumerate() {
                        // A member other than the input shows what the tag adds.
                        let member = api
                            .tags
                            .and_then(|tags| tags.values("item", tag))
                            .and_then(|ids| ids.into_iter().find(|id| *id != input.id))
                            .and_then(|id| Stack::of(&id))
                            .unwrap_or_else(|| input.clone());
                        slots[18 + n] = decorated(
                            &member,
                            Some(&format!("#{tag}")),
                            &[],
                            allowed.binary_search(tag).is_ok(),
                        );
                        controls.push(Control {
                            slot: (18 + n) as u8,
                            tag: PROCESSING_ALTERNATIVE + n as u64,
                        });
                    }
                }
                controls.extend([
                    Control {
                        slot: 46,
                        tag: PROCESSING_CLEAR_INPUTS,
                    },
                    Control {
                        slot: 47,
                        tag: PROCESSING_CLEAR_OUTPUTS,
                    },
                    Control {
                        slot: 49,
                        tag: PROCESSING_ALTERNATIVES,
                    },
                ]);
                pattern_type_button(pattern_type, &mut slots, &mut controls);
                format!(
                    "Processing Pattern - {} input / {} output",
                    editor.pattern.inputs.iter().flatten().count(),
                    editor.pattern.outputs.iter().flatten().count(),
                )
            } else if editor_mode {
                let Some(editor) = special::load(world, site) else {
                    return false;
                };
                if pattern_type == special::PatternType::Stonecutter {
                    slots[0] = editor
                        .stonecutter_input
                        .as_ref()
                        .map(|item| item.raw.clone());
                    controls.push(Control {
                        slot: 0,
                        tag: STONECUTTER_INPUT,
                    });
                    let results = editor
                        .stonecutter_input
                        .as_ref()
                        .and_then(|input| stonecutter_results(api, world, input))
                        .unwrap_or_default();
                    for (n, result) in results
                        .iter()
                        .take(usize::from(special::STONECUTTER_RESULTS))
                        .enumerate()
                    {
                        let selected = editor.stonecutter_output.as_ref().is_some_and(|output| {
                            output.same_item(result) && output.count == result.count
                        });
                        slots[1 + n] = decorated(result, None, &[], selected);
                    }
                    controls.extend((0..special::STONECUTTER_RESULTS).map(|n| Control {
                        slot: (1 + n) as u8,
                        tag: STONECUTTER_OUTPUT + u64::from(n),
                    }));
                } else {
                    for (index, item) in editor.smithing.iter().enumerate() {
                        slots[index] = item.as_ref().map(|item| item.raw.clone());
                        controls.push(Control {
                            slot: index as u8,
                            tag: SMITHING_INPUT + index as u64,
                        });
                    }
                    slots[4] =
                        smithing_result(api, world, &editor.smithing).map(|result| result.raw);
                }
                slots[46] = indicator("minecraft:barrier");
                controls.push(Control {
                    slot: 46,
                    tag: PATTERN_EDITOR_CLEAR,
                });
                pattern_type_button(pattern_type, &mut slots, &mut controls);
                format!("{} Pattern", pattern_type.name())
            } else if role == Role::CraftingGrid {
                let Some((saved, pattern)) = matrix::load(world, site) else {
                    return false;
                };
                for (index, item) in saved.items.iter().enumerate() {
                    slots[matrix_menu::FIRST + index] = item.as_ref().map(|item| item.raw.clone());
                }
                matrix_menu::result_slots(api, world, &pattern, &mut slots);
                controls.extend(matrix_menu::controls());
                slots[35] = Stack::of("minecraft:chest").and_then(|icon| {
                    decorated(&icon, Some("Clear matrix to inventory"), &[], false)
                });
                controls.push(Control {
                    slot: 35,
                    tag: CLEAR_TO_INVENTORY,
                });
                slots[46] = indicator("minecraft:barrier");
                controls.push(Control {
                    slot: 46,
                    tag: CLEAR_PATTERN,
                });
                shown_matrix = Some(saved);
                format!(
                    "{} - {} items / {} pages",
                    definition.label, count, total_pages
                )
            } else if role == Role::PatternGrid {
                let Some(pattern) = craft::load(world, site) else {
                    return false;
                };
                for (index, item) in pattern.slots.iter().enumerate() {
                    slots[36 + index] = item.as_ref().map(|item| item.raw.clone());
                    controls.push(Control {
                        slot: (36 + index) as u8,
                        tag: PATTERN_SELECT + index as u64,
                    });
                }
                slots[46] = indicator("minecraft:barrier");
                controls.push(Control {
                    slot: 46,
                    tag: CLEAR_PATTERN,
                });
                if let Some(choices) = matching_recipes(api.crafting, world, &pattern) {
                    if let Some(recipe) = pattern.selected_recipe(&choices) {
                        slots[49] = Some(recipe.result.clone());
                    }
                    if choices.len() > 1 {
                        slots[47] = indicator("minecraft:arrow");
                    }
                }
                controls.push(Control {
                    slot: 47,
                    tag: CYCLE_RECIPE,
                });
                if role == Role::PatternGrid {
                    slots[35] = Stack::of(if pattern.fuzzy {
                        "minecraft:lime_dye"
                    } else {
                        "minecraft:gray_dye"
                    })
                    .and_then(|icon| {
                        decorated(
                            &icon,
                            Some(if pattern.fuzzy {
                                "Fuzzy mode: On"
                            } else {
                                "Fuzzy mode: Off"
                            }),
                            &[],
                            false,
                        )
                    });
                    controls.push(Control {
                        slot: 35,
                        tag: PATTERN_FUZZY,
                    });
                    pattern_type_button(pattern_type, &mut slots, &mut controls);
                }
                format!(
                    "{} - {} items / {} pages",
                    definition.label, count, total_pages
                )
            } else {
                format!(
                    "{} - {} types / {} pages",
                    if opened.wireless() {
                        opened.label()
                    } else {
                        "Refined Storage"
                    },
                    count,
                    total_pages
                )
            }
        }
        Role::Monitor => {
            let active = opened.remote().is_none_or(|(remote, _)| {
                remote
                    .opening_active()
                    .unwrap_or_else(|| opened.valid(player, dim, site))
            });
            let (title, listed, selected) = monitor::build(
                api,
                world,
                (site, wired_grid),
                active.then_some(player.name()),
                &mut page,
                &mut slots,
                &mut controls,
            );
            tasks = listed;
            monitor_selected = selected;
            if opened.wireless() {
                opened.label().to_owned()
            } else {
                title
            }
        }
        _ => return false,
    };
    let id = NEXT_SESSION.fetch_add(1, Ordering::Relaxed);
    let is_matrix = shown_matrix.is_some();
    let samples = grid.as_ref().map(grid_search::Grid::samples);
    let searchable = samples.is_some();
    let is_monitor = role == Role::Monitor;
    let receiver_monitor = is_monitor && wired_grid.is_some();
    let is_manager = role == Role::AutocrafterManager;
    let manager_access = is_manager.then(|| manager::access(shown_manager.as_ref()));
    let edit_amount = request
        .as_ref()
        .map(|(key, amount)| amount.input(key.item().is_none()))
        .or(processing_input);
    let text_player = if is_manager || edit_amount.is_some() || bridge_status.is_some() {
        player.with_entity_context(|_, entity| entity.id())
    } else {
        None
    };
    let display_name = (opened == Opened::AtBlock
        && request.is_none()
        && processing_amount.is_none()
        && !station
        && !deposit
        && matches!(
            role,
            Role::Controller | Role::Grid | Role::CraftingGrid | Role::PatternGrid
        ))
    .then(|| device_title_component(&snapshot.nbt))
    .flatten();
    let session = Session {
        owner: player.name().into(),
        owner_uuid: security_manager::player_uuid(player),
        dimension: dim.into(),
        site,
        role,
        block: definition.role,
        incarnation: snapshot.incarnation,
        state: snapshot.state,
        created: moddedmc_api::tick_count(),
        page,
        opened,
        grid,
        wired_grid,
        snapshot: snapshot.nbt,
        request,
        preview_browser,
        processing_amount,
        priority_edit,
        station,
        processing_row,
        deposit: shown_deposit,
        tasks,
        monitor_selected,
        shown: if searchable || is_monitor || role == Role::Exporter {
            slots.clone()
        } else {
            Vec::new()
        },
        matrix: shown_matrix,
        manager: shown_manager,
        manager_search: manager_search.into(),
        text_player,
        bridge_status: bridge_status.clone(),
    };
    // Changing a sample must leave the carried stack available for the next
    // cell. Only the pattern editor with unchanged controls reuses the view.
    if let Some(existing) = update {
        return role == Role::PatternGrid
            && searchable
            && grid_search::publish(api, world, existing, session);
    }
    let Ok(mut sessions) = SESSIONS.lock() else {
        return false;
    };
    let now = moddedmc_api::tick_count();
    sessions.retain(|_, existing| {
        existing.owner != session.owner && now.saturating_sub(existing.created) <= SESSION_TTL
    });
    sessions.insert(id, session);
    HAS_MONITOR_SESSIONS.store(
        sessions.values().any(|s| s.role == Role::Monitor),
        Ordering::Release,
    );
    export_status::HAS_VIEWS.store(
        sessions.values().any(|s| s.role == Role::Exporter),
        Ordering::Release,
    );
    bridge::HAS_VIEWS.store(
        sessions.values().any(|s| s.bridge_status.is_some()),
        Ordering::Release,
    );
    drop(sessions);
    // The released processing ghosts distinguish unmodified empty clicks
    // from Shift. Bind only their live controls, not the catalogue or a
    // physical slot, to the existing button-aware managed result callback.
    let pattern_buttons = controls.iter().fold(0u64, |mask, control| {
        if (PROCESSING_INPUT_SELECT..PROCESSING_INPUT_SELECT + 9).contains(&control.tag)
            || (PROCESSING_OUTPUT_SELECT..PROCESSING_OUTPUT_SELECT + 9).contains(&control.tag)
        {
            mask | (1 << control.slot)
        } else {
            mask
        }
    });
    let opened = if searchable
        || station
        || pattern_buttons != 0
        || is_monitor
        || is_manager
        || matches!(
            role,
            Role::Interface | Role::Exporter | Role::NetworkTransmitter
        )
        || edit_amount.is_some()
    {
        let access = if is_matrix {
            matrix_menu::access()
        } else if let Some(access) = interface_access {
            access
        } else if let Some(access) = manager_access.as_ref() {
            access.clone()
        } else {
            monitor::access().to_vec()
        };
        api.managed.open_with_display_name(
            player,
            api.matrix_kind,
            id,
            (&title, display_name.as_deref()),
            ManagedSlots {
                world,
                access: &access,
                controls: &controls,
                context: &matrix_menu::context(id),
            },
            || Some(slots),
        )
    } else {
        api.menus.open_with_display_name(
            player,
            api.kind,
            id,
            (&title, display_name.as_deref()),
            ActionSlots {
                world,
                access: &[Access {
                    take: false,
                    insert: false,
                }; MENU_SLOTS],
                controls: &controls,
            },
            || Some(slots),
        )
    };
    if !opened
        || (receiver_monitor
            && !wired_grid.is_some_and(|link| {
                monitor::allow_receiver_cancel(player, api.matrix_kind, id, link)
            }))
        || samples.is_some_and(|mask| {
            !api.catalogue
                .allow(player, api.matrix_kind, id, mask, 0, true)
        })
        || (pattern_buttons != 0
            && !api
                .result_actions
                .allow(player, api.matrix_kind, id, pattern_buttons))
        || (is_matrix
            && !api
                .result_actions
                .allow(player, api.matrix_kind, id, matrix_menu::RESULT_ACTIONS))
    {
        if let Ok(mut sessions) = SESSIONS.lock() {
            sessions.remove(&id);
            HAS_MONITOR_SESSIONS.store(
                sessions.values().any(|s| s.role == Role::Monitor),
                Ordering::Release,
            );
            bridge::HAS_VIEWS.store(
                sessions.values().any(|s| s.bridge_status.is_some()),
                Ordering::Release,
            );
        }
        return false;
    }
    if searchable {
        grid_search::attach(api, player, id, query);
        if matches!(role, Role::CraftingGrid | Role::PatternGrid) {
            api.recipe_transfers
                .attach(player, api.matrix_kind, id, grid_transfer::submit);
        }
    }
    if let Some(message) = &bridge_status {
        bridge::present(player, api.matrix_kind, id, message, &controls);
    }
    if let Some(initial) = edit_amount {
        request::present(
            player,
            api.matrix_kind,
            id,
            &initial,
            &controls,
            live_start,
            preview_graph.as_ref(),
        );
    }
    if let Some(access) = manager_access {
        manager::present(
            player,
            api.matrix_kind,
            id,
            manager_search,
            &access,
            &controls,
        );
    }
    // Source ghost slots copy a held stack on click; the stock menu only fires on an empty cursor.
    let ghost_slots = controls
        .iter()
        .filter(|control| {
            pattern_sample(control.tag)
                || matches!(control.tag, PROCESSING_ROW_UP | PROCESSING_ROW_DOWN)
                || (STORAGE_REMOVE..STORAGE_REMOVE + storage_policy::SLOTS as u64)
                    .contains(&control.tag)
                || (matches!(
                    role,
                    Role::Destructor
                        | Role::Constructor
                        | Role::Importer
                        | Role::Exporter
                        | Role::External
                        | Role::Detector
                        | Role::StorageMonitor
                        | Role::DiskInterface
                        | Role::Interface
                ) && (REMOVE_FILTER..REMOVE_FILTER + transfer::FILTER_SLOTS as u64)
                    .contains(&control.tag))
        })
        .fold(0u64, |mask, control| mask | 1 << control.slot);
    let kind =
        if matches!(role, Role::Interface | Role::Exporter) || searchable || pattern_buttons != 0 {
            api.matrix_kind
        } else {
            api.kind
        };
    if ghost_slots != 0 && !api.cursor.accept(player, kind, id, ghost_slots) {
        moddedmc_api::error("refinedstorage: grid ghost slots could not accept cursor clicks");
    }
    true
}

fn pattern_sample(tag: u64) -> bool {
    (PATTERN_SELECT..PATTERN_SELECT + 9).contains(&tag)
        || (PROCESSING_INPUT_SELECT..PROCESSING_OUTPUT_SELECT + 9).contains(&tag)
        || (STONECUTTER_INPUT..PATTERN_EDITOR_CLEAR).contains(&tag)
}

/// The held stack for a ghost-slot click: None without an open view, Some(None) when empty-handed.
fn cursor_ghost(api: &Runtime, ctx: &Action<'_>) -> Option<Option<Stack>> {
    let raw = api
        .cursor
        .get(&ctx.player, api.kind, ctx.inventory)
        .or_else(|| api.cursor.get(&ctx.player, api.matrix_kind, ctx.inventory))?;
    if raw.is_empty() {
        return Some(None);
    }
    Stack::parse(&raw).map(Some)
}

fn used(ctx: &mut UseBlock<'_>) -> BlockUseResult {
    let Some(api) = RUNTIME.get().copied() else {
        return BlockUseResult::Fail;
    };
    if let Some(result) = portable_grid::use_block(api, ctx) {
        return result;
    }
    let Some((definition, _)) = blocks::kind(api.content, ctx.state) else {
        return BlockUseResult::Pass;
    };
    let held = if ctx.with_item && ctx.stack.count() > 0 {
        ctx.stack.read().and_then(|bytes| Stack::parse(&bytes))
    } else {
        None
    };
    if let Some((opened, item)) = held.as_ref().and_then(|item| {
        Opened::item(&item.id, wireless_energy::Remote::default()).map(|opened| (opened, item))
    }) {
        // Binding itself does not open storage or spend FE. Every later use
        // still validates the live controller, range and all player permissions.
        let Ok(_guard) = OPERATIONS.lock() else {
            return BlockUseResult::Fail;
        };
        if !ctx
            .world
            .entity_snapshot(ctx.position)
            .is_some_and(|view| view.state == ctx.state)
        {
            return BlockUseResult::Pass;
        }
        if item.count != 1 {
            return BlockUseResult::Consume;
        }
        let Some(binding) = ctx
            .world
            .dimension_id()
            .and_then(|dim| wireless::bind(dim, ctx.position))
        else {
            return BlockUseResult::Fail;
        };
        let Some(updated) = wireless_energy::rebind(&item.raw, &binding) else {
            return BlockUseResult::Fail;
        };
        if !ctx.stack.write(&updated) {
            return BlockUseResult::Fail;
        }
        let target = if definition.role == Role::Controller {
            "Controller"
        } else {
            "network device"
        };
        ctx.action_bar(&format!("{} bound to this {target}", opened.label()));
        return BlockUseResult::Success;
    }
    if ctx.sneaking && ctx.with_item && colors::has_palette(definition.base()) {
        return colors::recolor(api.content, api.stacks, definition, ctx)
            .unwrap_or(BlockUseResult::Pass);
    }
    if !ctx.main_hand
        && !(definition.role == Role::StorageMonitor && ctx.with_item && ctx.stack.count() > 0)
    {
        return BlockUseResult::Pass;
    }
    if !current_block(api, ctx.world, ctx.position, definition.role) {
        return BlockUseResult::Fail;
    }
    let Some(player) = ctx.player.and_then(|entity| entity.as_player()) else {
        return BlockUseResult::Fail;
    };
    let role = definition.role;
    let Ok(_guard) = OPERATIONS.lock() else {
        return BlockUseResult::Fail;
    };
    if role != Role::Cable
        && !security_manager::can_open(api, ctx.world, ctx.position, role, &player)
    {
        ctx.action_bar("No permission to open this network device");
        return BlockUseResult::Success;
    }
    match role {
        Role::Constructor => constructor::use_block(api, ctx, &player, held.as_ref()),
        Role::SecurityManager => security_manager::use_block(api, ctx, &player, held.as_ref()),
        Role::NetworkTransmitter => bridge::use_block(api, ctx, &player, held.as_ref()),
        Role::NetworkReceiver => BlockUseResult::Pass,
        Role::Interface => interface::menu::use_block(api, ctx, &player, held.as_ref()),
        Role::DiskInterface => disk_interface::use_block(api, ctx, &player, held.as_ref()),
        Role::Drive => {
            if let Some(item) = held {
                if disk::Tier::from_item(&item.id).is_some() {
                    if disk::load_cartridge(&item).is_none() {
                        ctx.action_bar("Invalid or damaged storage disk");
                        return BlockUseResult::Success;
                    }
                    let prepared = disk::prepare_update(ctx.world, ctx.position, |drive| {
                        drive.install(&item).then_some(())
                    });
                    if prepared.is_some_and(|(snapshot, replacement, ())| {
                        player_storage::debit_held(
                            api,
                            ctx,
                            &item,
                            1,
                            ctx.position,
                            &snapshot,
                            &replacement,
                        )
                    }) {
                        ctx.action_bar("Storage disk installed and contents mounted");
                    } else {
                        ctx.action_bar("Drive is full, missing or changed");
                    }
                    return BlockUseResult::Success;
                }
                return BlockUseResult::TryEmptyHand;
            }
            if ctx.sneaking {
                // Ejection commits the cartridge and inventory slot together.
                let removed = disk::prepare_update(ctx.world, ctx.position, |drive| {
                    let index = drive.disks.iter().rposition(Option::is_some)?;
                    drive.eject(index)
                });
                if let Some((snapshot, replacement, disk)) = removed {
                    let item = disk.item();
                    if !item.as_ref().is_some_and(|bytes| {
                        player_storage::receive(
                            api,
                            &player,
                            ctx.world,
                            ctx.position,
                            &snapshot,
                            &replacement,
                            bytes,
                        )
                    }) {
                        ctx.action_bar("Disk delivery unavailable; storage unchanged");
                    } else {
                        ctx.action_bar("Storage disk and contents ejected");
                    }
                } else {
                    ctx.action_bar("No storage disk installed");
                }
                return BlockUseResult::Success;
            }
            let _ = show(&player, ctx.world, ctx.position, 0, Opened::AtBlock);
            BlockUseResult::Success
        }
        Role::Grid | Role::CraftingGrid | Role::PatternGrid => {
            match graph(api, ctx.world, ctx.position) {
                Ok(_) => {}
                Err(network::Error::MissingController)
                    if matches!(role, Role::Grid | Role::CraftingGrid)
                        && bridge::with_wired_grid(
                            api,
                            ctx.world,
                            ctx.position,
                            None,
                            |_, _, _| Some(()),
                        )
                        .is_some() => {}
                Err(network::Error::MissingController)
                    if role == Role::Grid
                        && bridge::relayed::resolve(api, ctx.world, ctx.position, None)
                            .is_some() => {}
                Err(_) => {
                    ctx.action_bar("Grid unavailable: exactly one controller is required and the device must have power");
                    return BlockUseResult::Success;
                }
            }
            if let Some(item) = held {
                if role == Role::PatternGrid && item.id == "refinedstorage:pattern" && !ctx.sneaking
                {
                    if item.count != 1 {
                        ctx.action_bar("Encode one blank Pattern at a time");
                        return BlockUseResult::Success;
                    }
                    if processing::load_editor(ctx.world, ctx.position)
                        .is_some_and(|editor| editor.enabled)
                    {
                        let Some(editor) = processing::load_editor(ctx.world, ctx.position) else {
                            return BlockUseResult::Fail;
                        };
                        if editor.pattern.inputs.iter().all(Option::is_none) {
                            ctx.action_bar("Processing Pattern needs an input");
                            return BlockUseResult::Success;
                        }
                        let Some(data) =
                            autocrafting::Installed::Processing(editor.pattern).fresh_item_data()
                        else {
                            ctx.action_bar("Pattern needs a valid output");
                            return BlockUseResult::Success;
                        };
                        if ctx.stack.set_data(&data) {
                            ctx.action_bar("Refined Storage processing Pattern encoded");
                        } else {
                            ctx.action_bar("Processing Pattern data could not be saved");
                        }
                        return BlockUseResult::Success;
                    }
                    let pattern_type = pattern_type(ctx.world, ctx.position);
                    if matches!(
                        pattern_type,
                        Some(
                            special::PatternType::Stonecutter | special::PatternType::SmithingTable
                        )
                    ) {
                        let Some(editor) = special::load(ctx.world, ctx.position) else {
                            return BlockUseResult::Fail;
                        };
                        let pattern = special_pattern(api, ctx.world, &editor);
                        let Some(data) = pattern
                            .as_ref()
                            .and_then(autocrafting::Installed::fresh_item_data)
                        else {
                            ctx.action_bar(
                                if pattern_type == Some(special::PatternType::Stonecutter) {
                                    "Select a stonecutter result to encode"
                                } else {
                                    "No matching smithing recipe to encode"
                                },
                            );
                            return BlockUseResult::Success;
                        };
                        if ctx.stack.set_data(&data) {
                            ctx.action_bar("Refined Storage Pattern encoded");
                        } else {
                            ctx.action_bar("Pattern data could not be saved");
                        }
                        return BlockUseResult::Success;
                    }
                    let Some(grid) = craft::load(ctx.world, ctx.position) else {
                        return BlockUseResult::Fail;
                    };
                    let Some(recipe) = selected_matching_recipe(api.crafting, ctx.world, &grid)
                    else {
                        ctx.action_bar("No matching crafting recipe to encode");
                        return BlockUseResult::Success;
                    };
                    if grid.placement(api.crafting, ctx.world, &recipe).is_none() {
                        ctx.action_bar("Recipe placement unavailable for this recipe");
                        return BlockUseResult::Success;
                    }
                    let Some(record) = autocrafting::RecipePattern::from_live(grid, &recipe) else {
                        return BlockUseResult::Fail;
                    };
                    let Some(data) = autocrafting::Installed::Crafting(record).fresh_item_data()
                    else {
                        return BlockUseResult::Fail;
                    };
                    if ctx.stack.set_data(&data) {
                        ctx.action_bar("Pattern encoded with actual recipe identity and output");
                    } else {
                        ctx.action_bar("Pattern encoding could not be persisted");
                    }
                    return BlockUseResult::Success;
                }
                if role == Role::PatternGrid {
                    return BlockUseResult::TryEmptyHand;
                }
                if matches!(role, Role::Grid | Role::CraftingGrid)
                    && fluid_storage::deposit_held(api, ctx, &player, &item, None)
                {
                    return BlockUseResult::Success;
                }
                if disk::Tier::from_item(&item.id).is_some() {
                    ctx.action_bar("Install storage disks into a connected Disk Drive");
                    return BlockUseResult::Success;
                }
                let Ok(net) = graph(api, ctx.world, ctx.position) else {
                    ctx.action_bar("Connect a single Controller and a Disk Drive");
                    return BlockUseResult::Success;
                };
                if !security_manager::allowed(
                    api,
                    ctx.world,
                    ctx.position,
                    &player,
                    security_manager::Permission::Insert,
                ) {
                    ctx.action_bar("No permission to insert resources");
                    return BlockUseResult::Success;
                }
                let (accepted, voided) = network_insert_held(api, ctx, &net, &item, player.name());
                if voided == 0 {
                    ctx.action_bar(&format!("Stored {accepted} items in network storage"));
                } else {
                    ctx.action_bar(&format!(
                        "Stored {} items in network storage; voided {voided}",
                        accepted - voided
                    ));
                }
                return BlockUseResult::Success;
            }
            if ctx.with_item {
                return BlockUseResult::TryEmptyHand;
            }
            if !show(&player, ctx.world, ctx.position, 0, Opened::AtBlock) {
                ctx.action_bar("Grid unavailable: exactly one controller is required");
            }
            BlockUseResult::Success
        }
        Role::Autocrafter => {
            if let Some(item) = held {
                if item.id == "refinedstorage:speed_upgrade" {
                    let prepared = autocrafting::prepare_update(ctx.world, ctx.position, |state| {
                        state.install_upgrade(&item).then_some(())
                    });
                    ctx.action_bar(match prepared {
                        Some((snapshot, replacement, ())) => {
                            if player_storage::debit_held(
                                api,
                                ctx,
                                &item,
                                1,
                                ctx.position,
                                &snapshot,
                                &replacement,
                            ) {
                                "Upgrade installed"
                            } else {
                                "Upgrade installation unavailable; Autocrafter unchanged"
                            }
                        }
                        None => "Autocrafter already has four speed upgrades",
                    });
                    return BlockUseResult::Success;
                }
                if item.id != "refinedstorage:pattern" {
                    return BlockUseResult::TryEmptyHand;
                }
                if item.count != 1 {
                    ctx.action_bar("Install one encoded Pattern at a time");
                    return BlockUseResult::Success;
                }
                if ctx.stack.data().is_none() {
                    ctx.action_bar("This Pattern is blank; encode it at a Pattern Grid");
                    return BlockUseResult::Success;
                };
                let Some(pattern) = autocrafting::MappedCard::parse(&item.raw) else {
                    ctx.action_bar("Invalid saved Pattern recipe");
                    return BlockUseResult::Success;
                };
                let resolves = match &pattern.recipe {
                    autocrafting::Installed::Crafting(recipe) => {
                        unique_recipe(api.crafting, ctx.world, recipe)
                    }
                    autocrafting::Installed::Processing(_) => true,
                    autocrafting::Installed::Stonecutter(_)
                    | autocrafting::Installed::SmithingTable(_) => {
                        pattern_layout(api, ctx.world, &pattern).is_some()
                    }
                };
                if !resolves {
                    ctx.action_bar("Pattern recipe is missing or has a conflicting definition");
                    return BlockUseResult::Success;
                }
                let prepared = autocrafting::prepare_update(ctx.world, ctx.position, |state| {
                    state.install(pattern).then_some(())
                });
                ctx.action_bar(match prepared {
                    Some((snapshot, replacement, ())) => {
                        if player_storage::debit_held(
                            api,
                            ctx,
                            &item,
                            1,
                            ctx.position,
                            &snapshot,
                            &replacement,
                        ) {
                            "Autocrafter Pattern installed"
                        } else {
                            "Pattern installation unavailable; Autocrafter unchanged"
                        }
                    }
                    None => "Autocrafter is full",
                });
                return BlockUseResult::Success;
            }
            if ctx.with_item {
                return BlockUseResult::TryEmptyHand;
            }
            if !show(&player, ctx.world, ctx.position, 0, Opened::AtBlock) {
                ctx.action_bar("Autocrafter configuration unavailable");
            }
            BlockUseResult::Success
        }
        Role::Importer | Role::Exporter => {
            if let Some(item) = held {
                let exporter = role == Role::Exporter;
                if ctx.sneaking {
                    let result = transfer::update(ctx.world, ctx.position, exporter, |port| {
                        port.filters.remove(&item)
                    });
                    ctx.action_bar(if result {
                        "Removed transfer filter"
                    } else {
                        "Filter unchanged"
                    });
                } else if transfer::Upgrade::from_item(&item.id).is_some() {
                    if !exporter && item.id == constructor::AUTOCRAFTING_UPGRADE {
                        ctx.action_bar("Autocrafting Upgrade requires an Exporter");
                        return BlockUseResult::Success;
                    }
                    let prepared = transfer::prepare(ctx.world, ctx.position, exporter, |port| {
                        port.install_item(&item).then_some(())
                    });
                    ctx.action_bar(match prepared {
                        Some((snapshot, replacement, ())) => {
                            if player_storage::debit_held(
                                api,
                                ctx,
                                &item,
                                1,
                                ctx.position,
                                &snapshot,
                                &replacement,
                            ) {
                                "Transfer speed upgraded"
                            } else {
                                "Upgrade installation unavailable; port unchanged"
                            }
                        }
                        None => "Already at maximum speed",
                    });
                } else {
                    let changed =
                        transfer::update(ctx.world, ctx.position, exporter, |port| port.add(&item));
                    ctx.action_bar(if changed {
                        "Filter ghost item configured"
                    } else {
                        "Filter already present or full"
                    });
                }
                return BlockUseResult::Success;
            }
            if ctx.with_item {
                return BlockUseResult::TryEmptyHand;
            }
            let _ = show(&player, ctx.world, ctx.position, 0, Opened::AtBlock);
            BlockUseResult::Success
        }
        Role::StorageMonitor => {
            if let Some(item) = held {
                if ctx.sneaking {
                    return BlockUseResult::TryEmptyHand;
                }
                if storage_monitor::insert_fluid(api, ctx, &player, &item).is_some() {
                    return BlockUseResult::Success;
                }
                let moved = storage_monitor::insert(api, ctx, &player, &item);
                if moved > 0 {
                    ctx.action_bar(&format!("Inserted {moved} items"));
                }
                return BlockUseResult::Success;
            }
            if !ctx.main_hand {
                return BlockUseResult::Pass;
            }
            if storage_monitor::repeat_insert(api, ctx, &player).is_some() {
                return BlockUseResult::Success;
            }
            let _ = show(&player, ctx.world, ctx.position, 0, Opened::AtBlock);
            BlockUseResult::Success
        }
        Role::Detector => {
            if let Some(item) = held {
                let set =
                    detector::update(ctx.world, ctx.position, |config| config.set_filter(&item));
                ctx.action_bar(if set {
                    "Detector filter set"
                } else {
                    "Filter unchanged"
                });
                return BlockUseResult::Success;
            }
            if ctx.with_item {
                return BlockUseResult::TryEmptyHand;
            }
            let _ = show(&player, ctx.world, ctx.position, 0, Opened::AtBlock);
            BlockUseResult::Success
        }
        Role::Destructor => {
            if let Some(item) = held {
                if ctx.sneaking {
                    let removed = destructor::update(ctx.world, ctx.position, |config| {
                        let Some(index) = config.filters.iter().position(|entry| {
                            entry.as_ref().is_some_and(|entry| entry.same_item(&item))
                        }) else {
                            return false;
                        };
                        config.set_filter(index, None)
                    });
                    ctx.action_bar(if removed {
                        "Removed filter"
                    } else {
                        "Filter unchanged"
                    });
                } else if destructor::Upgrade::from_item(&item.id).is_some() {
                    let prepared = settings::prepare::<destructor::Destructor, _>(
                        ctx.world,
                        ctx.position,
                        |config| config.install_item(&item).then_some(()),
                    );
                    ctx.action_bar(match prepared {
                        Some((snapshot, replacement, ())) => {
                            if player_storage::debit_held(
                                api,
                                ctx,
                                &item,
                                1,
                                ctx.position,
                                &snapshot,
                                &replacement,
                            ) {
                                "Upgrade installed"
                            } else {
                                "Upgrade installation unavailable; Destructor unchanged"
                            }
                        }
                        None => "No room for this upgrade",
                    });
                } else {
                    let added =
                        destructor::update(ctx.world, ctx.position, |config| config.add(&item));
                    ctx.action_bar(if added {
                        "Filter ghost item configured"
                    } else {
                        "Filter already present or full"
                    });
                }
                return BlockUseResult::Success;
            }
            if ctx.with_item {
                return BlockUseResult::TryEmptyHand;
            }
            let _ = show(&player, ctx.world, ctx.position, 0, Opened::AtBlock);
            BlockUseResult::Success
        }
        Role::Controller => {
            if !ctx.with_item || ctx.stack.count() == 0 {
                if !show(&player, ctx.world, ctx.position, 0, Opened::AtBlock) {
                    ctx.action_bar("Controller network incomplete or conflicting");
                }
                BlockUseResult::Success
            } else {
                BlockUseResult::Pass
            }
        }
        Role::External => {
            if let Some(item) = held {
                let changed = transfer::update_external(ctx.world, ctx.position, |policy| {
                    if ctx.sneaking {
                        policy.filters.remove(&item)
                    } else {
                        policy.add(&item)
                    }
                });
                ctx.action_bar(if changed {
                    "External Storage item filter changed"
                } else {
                    "External Storage item filter unchanged or full"
                });
                return BlockUseResult::Success;
            }
            if ctx.with_item {
                return BlockUseResult::TryEmptyHand;
            }
            if !show(&player, ctx.world, ctx.position, 0, Opened::AtBlock) {
                ctx.action_bar("External Storage configuration unavailable");
            }
            BlockUseResult::Success
        }
        Role::Storage => {
            let Some(tier) = disk::Tier::from_block(definition.id) else {
                return BlockUseResult::Fail;
            };
            if let Some(item) = held {
                if tier.fluid() {
                    if fluid_storage::deposit_held(api, ctx, &player, &item, Some(tier)) {
                        return BlockUseResult::Success;
                    }
                    return BlockUseResult::TryEmptyHand;
                }
                if !security_manager::allowed(
                    api,
                    ctx.world,
                    ctx.position,
                    &player,
                    security_manager::Permission::Insert,
                ) {
                    ctx.action_bar("No permission to insert resources");
                    return BlockUseResult::Success;
                }
                let prepared = storage_policy::Target::at(ctx.world, ctx.position, Some(tier))
                    .and_then(|target| {
                        target.prepare_move_as(
                            ctx.world,
                            &item,
                            item.count,
                            true,
                            Some(player.name()),
                        )
                    });
                let moved = prepared.map_or_else(
                    storage_policy::Moved::default,
                    |(snapshot, replacement, moved)| {
                        if player_storage::debit_held(
                            api,
                            ctx,
                            &item,
                            moved.accepted,
                            ctx.position,
                            &snapshot,
                            &replacement,
                        ) {
                            moved
                        } else {
                            storage_policy::Moved::default()
                        }
                    },
                );
                let voided = moved.accepted - moved.stored;
                if voided == 0 {
                    ctx.action_bar(&format!(
                        "Stored {} items inside this Storage Block",
                        moved.stored
                    ));
                } else {
                    ctx.action_bar(&format!(
                        "Stored {} items inside this Storage Block; voided {voided}",
                        moved.stored
                    ));
                }
                return BlockUseResult::Success;
            }
            let _ = show(&player, ctx.world, ctx.position, 0, Opened::AtBlock);
            BlockUseResult::Success
        }
        Role::Wireless => {
            if let Some(item) = held {
                if matches!(item.id.as_str(), wireless::RANGE | wireless::CREATIVE_RANGE) {
                    let prepared = settings::prepare::<wireless::Transmitter, _>(
                        ctx.world,
                        ctx.position,
                        |state| state.install(&item).then_some(()),
                    );
                    ctx.action_bar(match prepared {
                        Some((snapshot, replacement, ())) => {
                            if player_storage::debit_held(
                                api,
                                ctx,
                                &item,
                                1,
                                ctx.position,
                                &snapshot,
                                &replacement,
                            ) {
                                "Wireless Transmitter range upgraded"
                            } else {
                                "Upgrade installation unavailable; transmitter unchanged"
                            }
                        }
                        None => "Wireless Transmitter has no room for this upgrade",
                    });
                    return BlockUseResult::Success;
                }
                return BlockUseResult::TryEmptyHand;
            }
            let _ = show(&player, ctx.world, ctx.position, 0, Opened::AtBlock);
            BlockUseResult::Success
        }
        Role::Monitor | Role::AutocrafterManager | Role::Relay => {
            let _ = show(&player, ctx.world, ctx.position, 0, Opened::AtBlock);
            BlockUseResult::Success
        }
        Role::Cable => BlockUseResult::Pass,
    }
}

/// An unresolved network has no resource or task authority. Do not register
/// a live network session or expose any actionable slots for this view.
fn show_inactive_wireless(
    api: Runtime,
    player: &Player<'_>,
    world: World<'_>,
    opened: Opened,
) -> bool {
    let id = NEXT_SESSION.fetch_add(1, Ordering::Relaxed);
    if !api.menus.open(
        player,
        api.kind,
        id,
        opened.label(),
        ActionSlots {
            world,
            access: &[Access {
                take: false,
                insert: false,
            }; MENU_SLOTS],
            controls: &[],
        },
        || Some(vec![None; MENU_SLOTS]),
    ) {
        return false;
    }
    if let Ok(mut sessions) = SESSIONS.lock() {
        sessions.retain(|_, session| session.owner != player.name());
        HAS_MONITOR_SESSIONS.store(
            sessions.values().any(|s| s.role == Role::Monitor),
            Ordering::Release,
        );
        bridge::HAS_VIEWS.store(
            sessions.values().any(|s| s.bridge_status.is_some()),
            Ordering::Release,
        );
    }
    true
}

fn use_wireless(ctx: &mut ItemUse<'_>) -> ItemUseResult {
    if ctx.phase != ItemUsePhase::Start
        || Opened::item(ctx.item, wireless_energy::Remote::default()).is_none()
    {
        return ItemUseResult::Pass;
    };
    let Some(entity) = ctx.player else {
        return ItemUseResult::Handled;
    };
    let Some(player) = entity.as_player() else {
        return ItemUseResult::Handled;
    };
    let Some(api) = RUNTIME.get().copied() else {
        return ItemUseResult::Handled;
    };
    let slot = if ctx.main_hand {
        let Some(slot) = entity.player_selected_slot().filter(|slot| *slot < 9) else {
            return ItemUseResult::Handled;
        };
        slot
    } else {
        40
    };
    let bound = ctx.stack.data().as_deref().and_then(wireless::bound);
    let foreign = bound
        .as_ref()
        .filter(|(dimension, _)| dimension != player.dimension())
        .and_then(|(dimension, _)| bridge::WorldKey::find(dimension));
    let remote = wireless_energy::Remote::new(slot, bound.as_ref().map(|(_, at)| *at), foreign);
    let Some(opened) = Opened::item(ctx.item, remote) else {
        return ItemUseResult::Handled;
    };
    let root = match bound {
        None => {
            moddedmc_api::info(
                "refinedstorage: use the wireless item on a network device to bind it",
            );
            None
        }
        Some((dimension, _))
            if (player.dimension() != dimension && foreign.is_none())
                || ctx.world.dimension_id() != Some(player.dimension()) =>
        {
            moddedmc_api::info("refinedstorage: wireless item bound to a different dimension");
            None
        }
        Some((_, anchor)) => {
            let access =
                match resolve_wireless_site(api, ctx.world, &player, anchor, foreign, opened) {
                    Ok(access) => access,
                    Err(()) => {
                        player.action_bar("No permission to open this network device");
                        return ItemUseResult::Handled;
                    }
                };
            if let Some(access) = access {
                if with_grid_network(api, ctx.world, access.site, access.wired, |source, net| {
                    Some(
                        security_manager::can_open(
                            api,
                            source,
                            net.controller,
                            Role::Controller,
                            &player,
                        ) && (!access.wired.is_some_and(bridge::WiredGrid::secured_monitor)
                            || security_manager::allowed(
                                api,
                                source,
                                net.controller,
                                &player,
                                security_manager::Permission::Autocrafting,
                            )),
                    )
                }) != Some(true)
                {
                    player.action_bar("No permission to open this network device");
                    return ItemUseResult::Handled;
                }
                Some(access)
            } else {
                moddedmc_api::info(
                    "refinedstorage: controller unavailable or outside powered transmitter range",
                );
                None
            }
        }
    };
    // Serialize a protected opening with this owner's live Card edits and
    // recheck the same link and OPEN permission before spending the real battery.
    let _protected_open = match root.and_then(|access| {
        access
            .wired
            .filter(|wired| wired.secured())
            .map(|link| (access.site, link))
    }) {
        Some((site, link)) => {
            let Ok(guard) = OPERATIONS.lock() else {
                return ItemUseResult::Handled;
            };
            let permissions: &[security_manager::Permission] = if link.secured_monitor() {
                &monitor::SECURED_PERMISSIONS
            } else {
                &[security_manager::Permission::Open]
            };
            if !current_wireless_site(api, ctx.world, &player, opened)
                .is_some_and(|access| access.site == site && access.wired == Some(link))
                || link
                    .security_witness(api, ctx.world, &player, permissions)
                    .is_none()
            {
                player.action_bar("No permission to open this network device");
                return ItemUseResult::Handled;
            }
            Some(guard)
        }
        None => None,
    };
    let Some(before) = ctx.stack.read() else {
        return ItemUseResult::Handled;
    };
    let Some(after) = wireless_energy::begin(&before, ctx.item, remote) else {
        return ItemUseResult::Handled;
    };
    let active = wireless_energy::active(&after, ctx.item, energy::required());
    if ctx.stack.write(&after) {
        let shown = match root {
            Some(access) if active || opened.monitor() => remote.opening(active, || {
                show_view_scoped(
                    &player,
                    ctx.world,
                    access.site,
                    0,
                    opened,
                    ViewMode::Overview,
                    access.wired,
                )
            }),
            _ => show_inactive_wireless(api, &player, ctx.world, opened),
        };
        if !shown {
            let _ = ctx.stack.write(&before);
        }
    }
    ItemUseResult::Handled
}

/// Return installed Drive disks when mined; Storage Blocks carry their own cell in native loot.
fn destroyed(ctx: &PlayerWillDestroy<'_>) {
    if ctx.creative {
        return;
    }
    let Some(api) = RUNTIME.get().copied() else {
        return;
    };
    let Some(role) = blocks::node(api.content, ctx.state).map(|node| node.role) else {
        return;
    };
    if !matches!(
        role,
        Role::Drive
            | Role::DiskInterface
            | Role::Storage
            | Role::Autocrafter
            | Role::CraftingGrid
            | Role::PatternGrid
            | Role::Destructor
            | Role::Constructor
            | Role::Importer
            | Role::Exporter
            | Role::Wireless
            | Role::SecurityManager
            | Role::NetworkTransmitter
    ) || !current_block(api, ctx.world, ctx.position, role)
    {
        return;
    }
    let Ok(_guard) = OPERATIONS.lock() else {
        return;
    };
    if role == Role::PatternGrid {
        if api.content.require_replaced().is_ok() {
            return;
        }
        pattern_station::drop_items(api, ctx);
        return;
    }
    if role == Role::SecurityManager {
        security_manager::drop_cards(api, ctx);
        return;
    }
    if role == Role::NetworkTransmitter {
        bridge::drop_card(api, ctx);
        return;
    }
    if role == Role::DiskInterface {
        disk_interface::drop_contents(api, ctx);
        return;
    }
    if role == Role::Constructor {
        constructor::drop_upgrades(api, ctx);
        return;
    }
    if role == Role::CraftingGrid {
        // `preRemoveSideEffects` drops the matrix.
        let Some(before) = ctx.world.entity_snapshot(ctx.position) else {
            return;
        };
        let Some((saved, _)) = matrix::decode(&before.nbt) else {
            return;
        };
        if saved.is_empty() {
            return;
        }
        let Some(bytes) = matrix::replacement(&before, &matrix::Matrix::default()) else {
            return;
        };
        if !ctx.world.compare_entity(ctx.position, &before, &bytes) {
            return;
        }
        // The block is about to go; whatever cannot drop stays saved for recovery.
        let mut kept = matrix::Matrix::default();
        for (cell, item) in kept.items.iter_mut().zip(&saved.items) {
            let Some(item) = item else {
                continue;
            };
            if api
                .stacks
                .spawn(
                    ctx.world,
                    [
                        f64::from(ctx.position.x) + 0.5,
                        f64::from(ctx.position.y) + 0.5,
                        f64::from(ctx.position.z) + 0.5,
                    ],
                    [0.0, 0.05, 0.0],
                    &item.raw,
                )
                .is_none()
            {
                *cell = Some(item.clone());
            }
        }
        if !kept.is_empty()
            && !ctx
                .world
                .entity_snapshot(ctx.position)
                .is_some_and(|cleared| {
                    matrix::replacement(&cleared, &kept).is_some_and(|bytes| {
                        ctx.world.compare_entity(ctx.position, &cleared, &bytes)
                    })
                })
        {
            moddedmc_api::error(
                "refinedstorage: Crafting Grid matrix could not be dropped or kept",
            );
        }
        return;
    }
    if matches!(
        role,
        Role::Destructor | Role::Importer | Role::Exporter | Role::Wireless
    ) {
        // `preRemoveSideEffects` drops the upgrades.
        let mut upgrades = Vec::new();
        let taken = if role == Role::Destructor {
            destructor::update(ctx.world, ctx.position, |config| {
                upgrades = std::mem::take(&mut config.upgrades);
                !upgrades.is_empty()
            })
        } else if role == Role::Wireless {
            wireless::update(ctx.world, ctx.position, |transmitter| {
                upgrades = std::mem::take(&mut transmitter.upgrades);
                !upgrades.is_empty()
            })
        } else {
            transfer::update(ctx.world, ctx.position, role == Role::Exporter, |port| {
                upgrades = std::mem::take(&mut port.upgrades);
                !upgrades.is_empty()
            })
        };
        if !taken {
            return;
        }
        for item in upgrades {
            let dropped = api.stacks.spawn(
                ctx.world,
                [
                    f64::from(ctx.position.x) + 0.5,
                    f64::from(ctx.position.y) + 0.5,
                    f64::from(ctx.position.z) + 0.5,
                ],
                [0.0, 0.05, 0.0],
                &item.raw,
            );
            if dropped.is_none() {
                moddedmc_api::error("refinedstorage: upgrade could not be dropped");
            }
        }
        return;
    }
    if role == Role::Autocrafter {
        // Like the source, breaking drops the patterns and upgrades; its tasks
        // go with it.
        let Some((patterns, upgrades)) = autocrafting::update(ctx.world, ctx.position, |state| {
            if state.patterns.is_empty() && state.upgrades.is_empty() {
                return None;
            }
            state.pattern_slots.clear();
            Some((
                std::mem::take(&mut state.patterns),
                std::mem::take(&mut state.upgrades),
            ))
        }) else {
            return;
        };
        for upgrade in upgrades {
            let dropped = api.stacks.spawn(
                ctx.world,
                [
                    f64::from(ctx.position.x) + 0.5,
                    f64::from(ctx.position.y) + 0.5,
                    f64::from(ctx.position.z) + 0.5,
                ],
                [0.0, 0.05, 0.0],
                &upgrade.raw,
            );
            if dropped.is_none() {
                moddedmc_api::error("refinedstorage: upgrade could not be dropped");
            }
        }
        for pattern in patterns {
            let bytes = pattern.bytes();
            if api
                .stacks
                .spawn(
                    ctx.world,
                    [
                        f64::from(ctx.position.x) + 0.5,
                        f64::from(ctx.position.y) + 0.7,
                        f64::from(ctx.position.z) + 0.5,
                    ],
                    [0.0, 0.05, 0.0],
                    bytes,
                )
                .is_none()
            {
                // The block is about to be removed by vanilla. Preserve the
                // original saved state for any external recovery system even
                // though this callback cannot veto the break.
                if autocrafting::update(ctx.world, ctx.position, |state| {
                    state.install(pattern).then_some(())
                })
                .is_none()
                {
                    moddedmc_api::error(
                        "refinedstorage: Autocrafter Pattern could not be restored after failed break drop",
                    );
                }
            }
        }
        return;
    }
    if role == Role::Storage {
        // The native block loot holds the cell. Never grant an additional filled disk.
        return;
    }
    for index in 0..disk::DRIVE_SLOTS {
        let Some(disk) = disk::update(ctx.world, ctx.position, |drive| drive.eject(index)) else {
            continue;
        };
        let Some(encoded) = disk.item() else {
            moddedmc_api::error("refinedstorage: disk content could not be encoded on break");
            if disk::update(ctx.world, ctx.position, |drive| {
                if !drive.disks.get(index).is_some_and(Option::is_none) {
                    return None;
                }
                drive.disks[index] = Some(disk);
                Some(())
            })
            .is_none()
            {
                moddedmc_api::error("refinedstorage: failed to restore unencoded break disk");
            }
            continue;
        };
        if api
            .stacks
            .spawn(
                ctx.world,
                [
                    f64::from(ctx.position.x) + 0.5,
                    f64::from(ctx.position.y) + 0.7,
                    f64::from(ctx.position.z) + 0.5,
                ],
                [0.0, 0.05, 0.0],
                &encoded,
            )
            .is_none()
            && disk::update(ctx.world, ctx.position, |drive| {
                if !drive.disks.get(index).is_some_and(Option::is_none) {
                    return None;
                }
                drive.disks[index] = Some(disk);
                Some(())
            })
            .is_none()
        {
            moddedmc_api::error("refinedstorage: could not restore disk after failed break drop");
        }
    }
}

fn use_pre_block(ctx: &mut interaction::UseOnBlock<'_>) -> interaction::UseResult {
    let portable = portable_grid::use_on(ctx);
    if !matches!(portable, interaction::UseResult::Pass) {
        return portable;
    }
    let wrench_result = wrench::use_on(ctx);
    if !matches!(wrench_result, interaction::UseResult::Pass) {
        return wrench_result;
    }
    if ctx.item == bridge::CARD {
        bridge::use_on(ctx)
    } else {
        configuration_card::use_on(ctx)
    }
}

fn use_immediate_item(ctx: &mut interaction::UseItem<'_>) -> interaction::UseResult {
    if portable_grid::is_item(ctx.item) {
        portable_grid::use_item(ctx)
    } else if ctx.item == regulator::ID {
        regulator::use_item(ctx)
    } else if security_card::is_card(ctx.item) {
        security_card::use_item(ctx)
    } else if ctx.item == bridge::CARD {
        bridge::use_item(ctx)
    } else {
        configuration_card::use_item(ctx)
    }
}

fn action(ctx: Action<'_>) {
    apply_action(ctx, false);
}

fn apply_action(ctx: Action<'_>, serial: bool) {
    let Some(api) = RUNTIME.get().copied() else {
        return;
    };
    if grid_search::catalogue::action(api, &ctx) {
        return;
    }
    if security_card::action(api, &ctx) {
        return;
    }
    if regulator::action(api, &ctx) {
        return;
    }
    let Some(session) = SESSIONS
        .lock()
        .ok()
        .and_then(|all| all.get(&ctx.inventory).cloned())
    else {
        return;
    };
    if !session.can_interact(api, ctx.world, &ctx.player) {
        return;
    }
    if !serial
        && (session.grid.as_ref().is_some_and(|grid| grid.serial)
            || (session.role == Role::CraftingGrid
                && matches!(ctx.tag, CRAFT_RECIPE | CRAFT_STACK | CLEAR_PATTERN)
                && grid_transfer::linked_sided_action(api, ctx.world, &session)))
    {
        grid_search::deferred::action(&ctx, session.site);
        return;
    }
    let Ok(_guard) = OPERATIONS.lock() else {
        return;
    };
    let protected_monitor = session
        .wired_grid
        .is_some_and(bridge::WiredGrid::secured_monitor);
    if !secured_monitor_permissions(api, ctx.world, &ctx.player, session.wired_grid).map_or_else(
        || security_manager::can_open(api, ctx.world, session.site, session.block, &ctx.player),
        |allowed| allowed && session.monitor_route_matches(api, ctx.world, &ctx.player),
    ) {
        ctx.player
            .action_bar("No permission to open this network device");
        return;
    }
    if !protected_monitor
        && (session.role == Role::Monitor || session.request.is_some())
        && !security_manager::allowed(
            api,
            ctx.world,
            session.site,
            &ctx.player,
            security_manager::Permission::Autocrafting,
        )
    {
        ctx.player
            .action_bar("No permission for network autocrafting");
        return;
    }
    let Some(snapshot) = ctx.world.entity_snapshot(session.site) else {
        return;
    };
    if !blocks::same_view_state(api.content, session.state, snapshot.state)
        || snapshot.incarnation != session.incarnation
        || !same_view(session.block, &session.snapshot, &snapshot.nbt)
        || !current_block(api, ctx.world, session.site, session.block)
    {
        return;
    }
    if matches!(
        session.role,
        Role::Grid | Role::CraftingGrid | Role::PatternGrid | Role::Monitor
    ) && with_item_grid_network(
        api,
        ctx.world,
        session.site,
        session.wired_grid,
        session.grid.as_ref().and_then(grid_search::Grid::relay),
        |source, net| {
            Some(
                (session.wired_grid.is_none()
                    && session
                        .grid
                        .as_ref()
                        .and_then(grid_search::Grid::relay)
                        .is_none())
                    || security_manager::allowed(
                        api,
                        source,
                        net.controller,
                        &ctx.player,
                        security_manager::Permission::Open,
                    ) && (!protected_monitor
                        || security_manager::allowed(
                            api,
                            source,
                            net.controller,
                            &ctx.player,
                            security_manager::Permission::Autocrafting,
                        )),
            )
        },
    ) != Some(true)
    {
        return;
    }
    if ctx.tag == fluid_storage::OPEN
        && session.deposit.is_none()
        && session.request.is_none()
        && (matches!(session.role, Role::Grid | Role::CraftingGrid)
            || (session.role == Role::Controller
                && session.opened.wireless()
                && session.wired_grid.is_none_or(|link| {
                    fluid_storage::charged_receiver_available(session.opened, Some(link))
                })))
    {
        let query = session.grid.as_ref().map_or("", |grid| grid.query.as_str());
        fluid_storage::show(
            api,
            &ctx,
            session.site,
            session.opened,
            session.wired_grid,
            query,
        );
        return;
    }
    if session.station {
        pattern_station::action(api, &ctx, &session, &snapshot);
        return;
    }
    if ctx.tag == pattern_station::OPEN
        && session.role == Role::PatternGrid
        && session.grid.is_some()
    {
        show_view(
            &ctx.player,
            ctx.world,
            session.site,
            0,
            session.opened,
            ViewMode::PatternStation,
        );
        return;
    }
    if let Some(edit) = session.priority_edit {
        edit.action(api, &ctx, &session);
        return;
    }
    if let Some(slot) = session.processing_amount {
        slot.action(api, &ctx, &session);
        return;
    }
    if let Some(inventory) = &session.deposit {
        if ctx.tag == WIRELESS_DEPOSIT_BACK {
            let _ = show(
                &ctx.player,
                ctx.world,
                session.site,
                session.page,
                session.opened,
            );
            return;
        }
        let Some(slot) = ctx
            .tag
            .checked_sub(WIRELESS_DEPOSIT_SLOT)
            .and_then(|slot| u32::try_from(slot).ok())
            .filter(|slot| *slot < 36)
        else {
            return;
        };
        let Some(item) = inventory.get(slot as usize).and_then(Option::as_ref) else {
            return;
        };
        let Ok(net) = graph(api, ctx.world, session.site) else {
            return;
        };
        if !security_manager::allowed(
            api,
            ctx.world,
            session.site,
            &ctx.player,
            security_manager::Permission::Insert,
        ) {
            ctx.player.action_bar("No permission to insert resources");
            return;
        }
        let Some(charge) = session.opened.charge(
            &ctx.player,
            &session.dimension,
            session.site,
            wireless_energy::Cost::Insert,
        ) else {
            return;
        };
        if fluid_storage::from_bucket(item).is_some()
            && let Some(targets) = fluid_storage::BucketTargets::network(api, ctx.world, &net, true)
            && targets.has_capacity(ctx.world)
        {
            let moved = ctx
                .player
                .with_entity_context(|_, entity| {
                    fluid_storage::deposit_bucket_charged(
                        api,
                        ctx.world,
                        entity,
                        slot,
                        item,
                        &targets,
                        ctx.player.name(),
                        Some(&charge),
                    )
                })
                .unwrap_or(false);
            ctx.player.action_bar(if moved {
                "Stored 1000 mB in fluid storage"
            } else {
                "Fluid storage cannot accept a whole bucket"
            });
            let _ = show_view(
                &ctx.player,
                ctx.world,
                session.site,
                session.page,
                session.opened,
                ViewMode::Deposit,
            );
            return;
        }
        let (accepted, voided) = ctx
            .player
            .with_entity_context(|_, entity| {
                let Some(mut debit) =
                    player_storage::HeldDebit::from_slot(entity, ctx.world, slot, item, charge)
                else {
                    return (0, 0);
                };
                network_insert_debit(api, ctx.world, &net, item, ctx.player.name(), &mut debit)
            })
            .unwrap_or((0, 0));
        ctx.player
            .action_bar(&format!("Deposited {accepted} items ({voided} voided)"));
        let _ = show_view(
            &ctx.player,
            ctx.world,
            session.site,
            session.page,
            session.opened,
            ViewMode::Deposit,
        );
        return;
    }
    if ctx.tag == WIRELESS_DEPOSIT
        && session.opened.wireless()
        && !session.opened.monitor()
        && session.request.is_none()
    {
        let _ = show_view(
            &ctx.player,
            ctx.world,
            session.site,
            session.page,
            session.opened,
            ViewMode::Deposit,
        );
        return;
    }
    if let Some((resource, amount)) = &session.request {
        if session.role == Role::StorageMonitor
            && !storage_monitor::request_enabled(ctx.world, session.site, resource)
        {
            return;
        }
        let mut browser = session.preview_browser;
        if ctx.tag == request::MAX && !browser.admit_max(std::time::Instant::now()) {
            ctx.player
                .action_bar("Max is available once every five seconds");
            return;
        }
        if ctx.tag == request::START {
            let result = request::with_owner(
                api,
                ctx.world,
                session.site,
                &ctx.player,
                session.wired_grid,
                |source, at| {
                    Some(request::start_resource(
                        api,
                        source,
                        at,
                        resource.clone(),
                        amount.planning_units(resource.item().is_none()),
                    ))
                },
            )
            .unwrap_or(Err("Autocrafter unavailable"));
            match result {
                Ok(()) => {
                    ctx.player.action_bar("Autocrafting task started");
                    if session.role != Role::StorageMonitor
                        && matches!(resource, autocrafting::Resource::Fluid(_))
                    {
                        fluid_storage::show(
                            api,
                            &ctx,
                            session.site,
                            session.opened,
                            session.wired_grid,
                            "",
                        );
                    } else {
                        let _ = show(
                            &ctx.player,
                            ctx.world,
                            session.site,
                            session.page,
                            session.opened,
                        );
                    }
                }
                Err(reason) => ctx.player.action_bar(reason),
            }
        } else if let Some(browser) = session.preview_browser.navigate(ctx.tag) {
            let _ = show_view_scoped(
                &ctx.player,
                ctx.world,
                session.site,
                session.page,
                session.opened,
                ViewMode::ExactRequest(resource.clone(), *amount, browser),
                session.wired_grid,
            );
        } else if let Some(amount) = request::with_owner(
            api,
            ctx.world,
            session.site,
            &ctx.player,
            session.wired_grid,
            |source, at| request::amount(api, source, at, resource, *amount, ctx.tag),
        ) {
            let _ = show_view_scoped(
                &ctx.player,
                ctx.world,
                session.site,
                session.page,
                session.opened,
                ViewMode::ExactRequest(resource.clone(), amount, browser),
                session.wired_grid,
            );
        }
        return;
    }
    match session.role {
        Role::AutocrafterManager => manager::select(&session, &ctx),
        Role::Interface => {
            let _ = interface::menu::action(api, &ctx, &session);
        }
        Role::Relay => {
            if relay::action(&ctx, session.site) {
                let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
            }
        }
        Role::Constructor => {
            if constructor::menu_action(api, &ctx, session.site) {
                let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
            }
        }
        Role::NetworkTransmitter => {
            if bridge::menu_action(api, &ctx, session.site) {
                let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
            }
        }
        Role::NetworkReceiver => {}
        Role::DiskInterface => {
            if disk_interface::menu_action(api, &ctx, session.site) {
                let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
            }
        }
        Role::SecurityManager => {
            if security_manager::menu_action(api, &ctx, session.site) {
                let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
            }
        }
        Role::Monitor => {
            if !monitor::action_slot(ctx.tag)
                .and_then(|slot| session.shown.get(slot))
                .is_some_and(Option::is_some)
            {
                return;
            }
            let page = match ctx.tag {
                monitor::PREVIOUS => session.page.saturating_sub(1),
                monitor::NEXT => session.page + 1,
                monitor::ITEMS_PREVIOUS | monitor::ITEMS_NEXT => {
                    monitor::move_items(
                        ctx.player.name(),
                        &session.tasks,
                        ctx.tag == monitor::ITEMS_NEXT,
                    );
                    session.page
                }
                monitor::CANCEL | monitor::CANCEL_ALL if session.wired_grid.is_some() => {
                    if !monitor::pay_receiver_cancel(api, &ctx, &session) {
                        return;
                    }
                    session.page
                }
                monitor::CANCEL => {
                    let active =
                        monitor::listed(api, ctx.world, (session.site, session.wired_grid));
                    if let Some(current) = session
                        .monitor_selected
                        .filter(|current| active.contains(current))
                    {
                        let charge = session.opened.charge(
                            &ctx.player,
                            &session.dimension,
                            session.site,
                            wireless_energy::Cost::Cancel,
                        );
                        if !session.opened.wireless() || charge.is_some() {
                            monitor::cancel(
                                api,
                                &ctx.player,
                                ctx.world,
                                (session.site, &snapshot),
                                &[current],
                                charge.as_ref(),
                            );
                        }
                    }
                    session.page
                }
                monitor::CANCEL_ALL => {
                    let all = monitor::listed(api, ctx.world, (session.site, session.wired_grid));
                    let charge = session.opened.charge(
                        &ctx.player,
                        &session.dimension,
                        session.site,
                        wireless_energy::Cost::CancelAll,
                    );
                    if !session.opened.wireless() || charge.is_some() {
                        monitor::cancel(
                            api,
                            &ctx.player,
                            ctx.world,
                            (session.site, &snapshot),
                            &all,
                            charge.as_ref(),
                        );
                    }
                    session.page
                }
                tag => {
                    let Some(index) = tag
                        .checked_sub(monitor::TASK)
                        .and_then(|slot| usize::try_from(slot).ok())
                        .filter(|slot| *slot < monitor::TASKS_PER_PAGE)
                        .map(|slot| session.page * monitor::TASKS_PER_PAGE + slot)
                    else {
                        return;
                    };
                    let Some(target) = session.tasks.get(index) else {
                        return;
                    };
                    if !monitor::listed(api, ctx.world, (session.site, session.wired_grid))
                        .contains(target)
                    {
                        return;
                    }
                    monitor::select(ctx.player.name(), target.1);
                    session.page
                }
            };
            let _ = show_view_scoped(
                &ctx.player,
                ctx.world,
                session.site,
                page,
                session.opened,
                ViewMode::Overview,
                session.wired_grid,
            );
        }
        Role::Drive | Role::Storage => {
            if storage_action(api, &ctx, session.site) {
                let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
                return;
            }
            if session.role == Role::Storage {
                return;
            }
            let Some(index) = ctx
                .tag
                .checked_sub(EJECT_DISK)
                .and_then(|index| usize::try_from(index).ok())
            else {
                return;
            };
            if index >= disk::DRIVE_SLOTS {
                return;
            }
            let Some((snapshot, replacement, disk)) =
                disk::prepare_update(ctx.world, session.site, |storage| storage.eject(index))
            else {
                return;
            };
            let Some(item) = disk.item() else {
                moddedmc_api::error("refinedstorage: could not encode ejected storage disk");
                return;
            };
            if !player_storage::receive(
                api,
                &ctx.player,
                ctx.world,
                session.site,
                &snapshot,
                &replacement,
                &item,
            ) {
                ctx.player
                    .action_bar("Disk delivery unavailable; storage unchanged");
                return;
            }
            ctx.player
                .action_bar("Storage disk ejected with its full contents");
            let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
        }
        Role::Grid | Role::CraftingGrid | Role::PatternGrid | Role::Controller => {
            let reopen = |page| {
                let query = session.grid.as_ref().map_or("", |grid| grid.query.as_str());
                show_view(
                    &ctx.player,
                    ctx.world,
                    session.site,
                    page,
                    session.opened,
                    if session.role == Role::PatternGrid
                        && pattern_type(ctx.world, session.site)
                            == Some(special::PatternType::Processing)
                    {
                        ViewMode::PatternWindow(
                            query,
                            session.processing_row,
                            (session.grid.is_some() && pattern_sample(ctx.tag))
                                .then_some(ctx.inventory),
                        )
                    } else if session.role == Role::PatternGrid
                        && session.grid.is_some()
                        && pattern_sample(ctx.tag)
                    {
                        ViewMode::PatternEdit(query, ctx.inventory)
                    } else {
                        ViewMode::GridSearch(query)
                    },
                );
            };
            if matches!(ctx.tag, PREVIOUS | NEXT) {
                let slot = if ctx.tag == PREVIOUS { 45 } else { 53 };
                if session.shown.get(slot).is_none_or(Option::is_none) {
                    return;
                }
                let page = if ctx.tag == PREVIOUS {
                    session.page.saturating_sub(1)
                } else {
                    session.page + 1
                };
                reopen(page);
                return;
            }
            if grid_preferences::toggle(ctx.world, &ctx.player, ctx.tag) {
                reopen(0);
                return;
            }
            if session.role == Role::PatternGrid {
                if matches!(ctx.tag, PROCESSING_ROW_UP | PROCESSING_ROW_DOWN) {
                    let Some(grid) = &session.grid else { return };
                    let previous = ctx.tag == PROCESSING_ROW_UP;
                    let button = if previous { 42 } else { 43 };
                    if session.shown.get(button).is_none_or(Option::is_none)
                        || pattern_type(ctx.world, session.site)
                            != Some(special::PatternType::Processing)
                    {
                        return;
                    }
                    let row = if previous {
                        session.processing_row.saturating_sub(1)
                    } else {
                        session.processing_row + 1
                    };
                    show_view(
                        &ctx.player,
                        ctx.world,
                        session.site,
                        session.page,
                        session.opened,
                        ViewMode::PatternWindow(&grid.query, row, Some(ctx.inventory)),
                    );
                    return;
                }
                let changed = match ctx.tag {
                    PATTERN_FUZZY => {
                        pattern_type(ctx.world, session.site)
                            == Some(special::PatternType::Crafting)
                            && craft::update(ctx.world, session.site, |pattern| {
                                pattern.fuzzy = !pattern.fuzzy;
                                true
                            })
                    }
                    PROCESSING_TOGGLE_MODE => cycle_pattern_type(ctx.world, session.site),
                    PATTERN_EDITOR_CLEAR => special::update(ctx.world, session.site, |editor| {
                        editor.clear();
                        true
                    }),
                    STONECUTTER_INPUT => cursor_ghost(&api, &ctx).is_some_and(|held| {
                        special::update(ctx.world, session.site, |editor| {
                            editor.set_stonecutter_input(held.as_ref())
                        })
                    }),
                    tag if (SMITHING_INPUT..PATTERN_EDITOR_CLEAR).contains(&tag) => {
                        cursor_ghost(&api, &ctx).is_some_and(|held| {
                            special::update(ctx.world, session.site, |editor| {
                                editor.set_smithing((tag - SMITHING_INPUT) as usize, held.as_ref())
                            })
                        })
                    }
                    tag if (STONECUTTER_OUTPUT
                        ..STONECUTTER_OUTPUT + u64::from(special::STONECUTTER_RESULTS))
                        .contains(&tag) =>
                    {
                        special::update(ctx.world, session.site, |editor| {
                            let Some(result) = editor
                                .stonecutter_input
                                .as_ref()
                                .and_then(|input| stonecutter_results(api, ctx.world, input))
                                .and_then(|results| {
                                    results.into_iter().nth((tag - STONECUTTER_OUTPUT) as usize)
                                })
                            else {
                                return false;
                            };
                            editor.stonecutter_output = Some(result);
                            true
                        })
                    }
                    PROCESSING_SAMPLE_TYPE => processing::update_shown_editor(
                        ctx.world,
                        session.site,
                        &snapshot,
                        |editor| {
                            editor.sample_fluid = !editor.sample_fluid;
                            Some(())
                        },
                    )
                    .is_some(),
                    PROCESSING_ALTERNATIVES => processing::update_shown_editor(
                        ctx.world,
                        session.site,
                        &snapshot,
                        |editor| {
                            editor.select_next();
                            Some(())
                        },
                    )
                    .is_some(),
                    tag if (PROCESSING_ALTERNATIVE
                        ..PROCESSING_ALTERNATIVE + ALTERNATIVE_SLOTS as u64)
                        .contains(&tag) =>
                    {
                        processing::update_shown_editor(
                            ctx.world,
                            session.site,
                            &snapshot,
                            |editor| {
                                let input =
                                    editor.pattern.inputs[editor.selected?].as_ref()?.item()?;
                                let tag = alternative_tags(api, input)
                                    .into_iter()
                                    .nth((tag - PROCESSING_ALTERNATIVE) as usize)?;
                                editor.toggle_alternative(&tag).then_some(())
                            },
                        )
                        .is_some()
                    }
                    PROCESSING_CLEAR_INPUTS => processing::update_shown_editor(
                        ctx.world,
                        session.site,
                        &snapshot,
                        |editor| {
                            editor.clear_inputs();
                            Some(())
                        },
                    )
                    .is_some(),
                    PROCESSING_CLEAR_OUTPUTS => processing::update_shown_editor(
                        ctx.world,
                        session.site,
                        &snapshot,
                        |editor| {
                            editor.clear_outputs();
                            Some(())
                        },
                    )
                    .is_some(),
                    tag if (PROCESSING_INPUT_SELECT..PROCESSING_OUTPUT_SELECT + 9)
                        .contains(&tag) =>
                    {
                        let output = tag >= PROCESSING_OUTPUT_SELECT;
                        let index = (tag
                            - if output {
                                PROCESSING_OUTPUT_SELECT
                            } else {
                                PROCESSING_INPUT_SELECT
                            }) as usize
                            + session.processing_row * 3;
                        cursor_ghost(&api, &ctx).is_some_and(|held| {
                            let slot = processing::AmountSlot::new(output, index)
                                .at_row(session.processing_row);
                            if held.is_none() && !ctx.quick_move && slot.populated(&snapshot.nbt) {
                                show_view(
                                    &ctx.player,
                                    ctx.world,
                                    session.site,
                                    session.page,
                                    session.opened,
                                    ViewMode::ProcessingAmount(slot),
                                );
                                return false;
                            }
                            processing::update_shown_editor(
                                ctx.world,
                                session.site,
                                &snapshot,
                                |editor| editor.set(output, index, held.as_ref()).then_some(()),
                            )
                            .is_some()
                        })
                    }
                    _ => false,
                };
                if changed {
                    reopen(session.page);
                    return;
                }
            }
            if session.role == Role::CraftingGrid
                && matches!(
                    ctx.tag,
                    CRAFT_RECIPE | CRAFT_STACK | CLEAR_PATTERN | CYCLE_RECIPE | CLEAR_TO_INVENTORY
                )
            {
                let changed = match ctx.tag {
                    CLEAR_PATTERN => grid_transfer::clear(api, ctx.world, &session, &ctx.player),
                    CLEAR_TO_INVENTORY => {
                        matrix_menu::clear_to_inventory(api, ctx.world, session.site, &ctx.player)
                    }
                    CYCLE_RECIPE => {
                        matrix::load(ctx.world, session.site).is_some_and(|(_, pattern)| {
                            matching_recipes(api.crafting, ctx.world, &pattern).is_some_and(
                                |choices| {
                                    craft::update(ctx.world, session.site, |saved| {
                                        saved.cycle_recipe(&choices)
                                    })
                                },
                            )
                        })
                    }
                    _ => grid_transfer::craft(api, &ctx, &session, snapshot),
                };
                if changed {
                    matrix_menu::refresh(
                        api,
                        ctx.world,
                        &session.dimension,
                        session.site,
                        matches!(ctx.tag, CRAFT_RECIPE | CRAFT_STACK | CLEAR_PATTERN),
                    );
                }
                return;
            }
            if session.role == Role::PatternGrid
                && (PATTERN_SELECT..PATTERN_SELECT + 9).contains(&ctx.tag)
            {
                let index = (ctx.tag - PATTERN_SELECT) as usize;
                if cursor_ghost(&api, &ctx).is_some_and(|held| {
                    craft::update(ctx.world, session.site, |pattern| {
                        pattern.set(index, held.as_ref())
                    })
                }) {
                    reopen(session.page);
                }
                return;
            }
            if session.role == Role::PatternGrid && ctx.tag == CYCLE_RECIPE {
                let Some(pattern) = craft::load(ctx.world, session.site) else {
                    return;
                };
                let Some(choices) = matching_recipes(api.crafting, ctx.world, &pattern) else {
                    return;
                };
                if craft::update(ctx.world, session.site, |saved| {
                    saved.cycle_recipe(&choices)
                }) {
                    reopen(session.page);
                }
                return;
            }
            if session.role == Role::PatternGrid
                && ctx.tag == CLEAR_PATTERN
                && craft::update(ctx.world, session.site, |pattern| {
                    pattern.clear();
                    true
                })
            {
                reopen(session.page);
            }
        }
        Role::Autocrafter => {
            if (AUTO_REMOVE_UPGRADE
                ..AUTO_REMOVE_UPGRADE + u64::from(autocrafting::MAX_SPEED_UPGRADES))
                .contains(&ctx.tag)
            {
                let index = (ctx.tag - AUTO_REMOVE_UPGRADE) as usize;
                let removed = autocrafting::prepare_update(ctx.world, session.site, |state| {
                    (index < state.upgrades.len()).then(|| state.upgrades.remove(index))
                });
                if let Some((snapshot, replacement, upgrade)) = removed {
                    if !player_storage::receive(
                        api,
                        &ctx.player,
                        ctx.world,
                        session.site,
                        &snapshot,
                        &replacement,
                        &upgrade.raw,
                    ) {
                        ctx.player
                            .action_bar("Upgrade delivery unavailable; Autocrafter unchanged");
                        return;
                    }
                    let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
                }
            } else if ctx.tag == provider_priority::OPEN {
                if let Some(edit) = provider_priority::Edit::read(&snapshot.nbt) {
                    edit.show(&ctx.player, ctx.world, session.site);
                }
            } else if matches!(ctx.tag, AUTO_POWER | AUTO_LOCK_MODE | AUTO_MANAGER_VISIBLE) {
                if ctx.tag == AUTO_LOCK_MODE
                    && chaining_root(api, ctx.world, session.site) != Some(session.site)
                {
                    let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
                    return;
                }
                if autocrafting::update(ctx.world, session.site, |state| {
                    if ctx.tag == AUTO_POWER {
                        state.redstone = state.redstone.next();
                    } else if ctx.tag == AUTO_MANAGER_VISIBLE {
                        state.hidden_from_manager = !state.hidden_from_manager;
                    } else {
                        state.set_lock_mode(state.lock_mode.toggle());
                    }
                    Some(())
                })
                .is_some()
                {
                    let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
                }
            } else if (AUTO_QUEUE..AUTO_QUEUE + 9).contains(&ctx.tag) {
                if !security_manager::allowed(
                    api,
                    ctx.world,
                    session.site,
                    &ctx.player,
                    security_manager::Permission::Autocrafting,
                ) {
                    ctx.player
                        .action_bar("No permission for network autocrafting");
                    return;
                }
                let index = (ctx.tag - AUTO_QUEUE) as usize;
                match request_autocraft(api, ctx.world, session.site, index) {
                    Ok(()) => {
                        ctx.player.action_bar("Autocrafting task started");
                        let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
                    }
                    Err(reason) => ctx.player.action_bar(reason),
                }
            } else if (AUTO_DEQUEUE..AUTO_DEQUEUE + 9).contains(&ctx.tag) {
                if !security_manager::allowed(
                    api,
                    ctx.world,
                    session.site,
                    &ctx.player,
                    security_manager::Permission::Autocrafting,
                ) {
                    ctx.player
                        .action_bar("No permission for network autocrafting");
                    return;
                }
                let index = (ctx.tag - AUTO_DEQUEUE) as usize;
                if autocrafting::update(ctx.world, session.site, |state| {
                    let (result, _) = state.patterns.get(index)?.result_resource()?;
                    state.cancel_newest(&result).then_some(())
                })
                .is_some()
                {
                    ctx.player.action_bar("Autocrafting task cancelled");
                    let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
                }
            } else if (AUTO_EJECT..AUTO_EJECT + 9).contains(&ctx.tag) {
                let index = (ctx.tag - AUTO_EJECT) as usize;
                let Some(pattern) = autocrafting::load(ctx.world, session.site)
                    .and_then(|state| state.patterns.get(index).cloned())
                else {
                    return;
                };
                let saved_item = pattern.bytes();
                let removed = autocrafting::prepare_update(ctx.world, session.site, |state| {
                    if !state.patterns.get(index)?.same(&pattern) {
                        return None;
                    }
                    state.eject(index)
                });
                let Some((snapshot, replacement, _)) = removed else {
                    return;
                };
                if !player_storage::receive(
                    api,
                    &ctx.player,
                    ctx.world,
                    session.site,
                    &snapshot,
                    &replacement,
                    saved_item,
                ) {
                    ctx.player
                        .action_bar("Pattern delivery unavailable; Autocrafter unchanged");
                    return;
                }
                ctx.player.action_bar("Installed Pattern returned");
                let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
            }
        }
        Role::Importer | Role::Exporter => {
            let exporter = session.role == Role::Exporter;
            let changed = match ctx.tag {
                tag if (REMOVE_UPGRADE..REMOVE_UPGRADE + 4).contains(&tag) => {
                    let index = (tag - REMOVE_UPGRADE) as usize;
                    let prepared = transfer::prepare(ctx.world, session.site, exporter, |port| {
                        (index < port.upgrades.len()).then(|| port.upgrades.remove(index))
                    });
                    if let Some((snapshot, replacement, upgrade)) = prepared {
                        if player_storage::receive(
                            api,
                            &ctx.player,
                            ctx.world,
                            session.site,
                            &snapshot,
                            &replacement,
                            &upgrade.raw,
                        ) {
                            true
                        } else {
                            ctx.player
                                .action_bar("Upgrade delivery unavailable; port unchanged");
                            false
                        }
                    } else {
                        false
                    }
                }
                PORT_TOGGLE => transfer::update(ctx.world, session.site, exporter, |port| {
                    port.allowlist = !port.allowlist;
                    true
                }),
                PORT_POWER => transfer::update(ctx.world, session.site, exporter, |port| {
                    port.redstone = port.redstone.next();
                    true
                }),
                PORT_FUZZY => transfer::update(ctx.world, session.site, exporter, |port| {
                    port.fuzzy = !port.fuzzy;
                    true
                }),
                PORT_SCHEDULE if exporter => {
                    transfer::update(ctx.world, session.site, true, |port| {
                        port.scheduling = port.scheduling.next();
                        port.index = 0;
                        true
                    })
                }
                PORT_CLEAR => transfer::update(ctx.world, session.site, exporter, |port| {
                    port.clear_filters()
                }),
                PORT_RESOURCE => transfer::update(ctx.world, session.site, exporter, |port| {
                    port.fluid_edit = !port.fluid_edit;
                    true
                }),
                tag if (REMOVE_FILTER..REMOVE_FILTER + transfer::FILTER_SLOTS as u64)
                    .contains(&tag) =>
                {
                    cursor_ghost(&api, &ctx).is_some_and(|held| {
                        transfer::update(ctx.world, session.site, exporter, |port| {
                            port.set_filter((tag - REMOVE_FILTER) as usize, held.as_ref())
                        })
                    })
                }
                _ => false,
            };
            if changed {
                let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
            }
        }
        Role::StorageMonitor => {
            let changed = match ctx.tag {
                storage_monitor::WITHDRAW_STACK | storage_monitor::WITHDRAW_ONE => {
                    let fluid =
                        storage_monitor::extract_fluid(api, ctx.world, session.site, &ctx.player);
                    let is_fluid = fluid.is_some();
                    let withdrawal = fluid.unwrap_or_else(|| {
                        storage_monitor::extract(
                            api,
                            ctx.world,
                            session.site,
                            &ctx.player,
                            ctx.tag == storage_monitor::WITHDRAW_STACK,
                        )
                    });
                    match withdrawal {
                        storage_monitor::Withdrawal::Unchanged => false,
                        storage_monitor::Withdrawal::Moved(moved) => {
                            if is_fluid {
                                ctx.player
                                    .action_bar("Extracted 1000 mB from fluid storage");
                            } else {
                                ctx.player.action_bar(&format!("Extracted {moved} items"));
                            }
                            true
                        }
                        storage_monitor::Withdrawal::Request(resource, amount) => {
                            let _ = show_view(
                                &ctx.player,
                                ctx.world,
                                session.site,
                                0,
                                session.opened,
                                ViewMode::Request(resource, amount),
                            );
                            return;
                        }
                    }
                }
                storage_monitor::REDSTONE => {
                    storage_monitor::update(ctx.world, session.site, |config| {
                        config.redstone = config.redstone.next();
                        true
                    })
                }
                storage_monitor::FUZZY => {
                    storage_monitor::update(ctx.world, session.site, |config| {
                        config.fuzzy = !config.fuzzy;
                        true
                    })
                }
                storage_monitor::RESOURCE_TYPE => {
                    storage_monitor::update(ctx.world, session.site, |config| {
                        config.fluid_edit = !config.fluid_edit;
                        true
                    })
                }
                REMOVE_FILTER => cursor_ghost(&api, &ctx).is_some_and(|held| {
                    storage_monitor::update(ctx.world, session.site, |config| {
                        config.set_filter(held.as_ref())
                    })
                }),
                _ => false,
            };
            if changed {
                let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
            }
        }
        Role::Detector => {
            let changed = match ctx.tag {
                DETECTOR_MODE => detector::update(ctx.world, session.site, |config| {
                    config.mode = config.mode.next();
                    true
                }),
                DETECTOR_FUZZY => detector::update(ctx.world, session.site, |config| {
                    config.fuzzy = !config.fuzzy;
                    true
                }),
                DETECTOR_RESOURCE => detector::update(ctx.world, session.site, |config| {
                    config.fluid_edit = !config.fluid_edit;
                    true
                }),
                REMOVE_FILTER => cursor_ghost(&api, &ctx).is_some_and(|held| {
                    detector::update(ctx.world, session.site, |config| match held.as_ref() {
                        Some(item) => config.set_filter(item),
                        None => config.clear_filter(),
                    })
                }),
                tag if (DETECTOR_STEP..DETECTOR_STEP + detector::STEPS.len() as u64)
                    .contains(&tag) =>
                {
                    let step = detector::STEPS[(tag - DETECTOR_STEP) as usize];
                    detector::update(ctx.world, session.site, |config| config.step(step))
                }
                tag if (DETECTOR_DECIMAL_STEP
                    ..DETECTOR_DECIMAL_STEP + detector::DECIMAL_STEPS.len() as u64)
                    .contains(&tag) =>
                {
                    let step = detector::DECIMAL_STEPS[(tag - DETECTOR_DECIMAL_STEP) as usize];
                    detector::update(ctx.world, session.site, |config| config.decimal_step(step))
                }
                _ => false,
            };
            if changed {
                let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
            }
        }
        Role::Destructor => {
            let changed = match ctx.tag {
                PORT_TOGGLE => destructor::update(ctx.world, session.site, |config| {
                    config.allowlist = !config.allowlist;
                    true
                }),
                DESTRUCTOR_PICKUP => destructor::update(ctx.world, session.site, |config| {
                    config.pickup = !config.pickup;
                    true
                }),
                DESTRUCTOR_RESOURCE => destructor::update(ctx.world, session.site, |config| {
                    config.fluid_edit = !config.fluid_edit;
                    true
                }),
                PORT_POWER => destructor::update(ctx.world, session.site, |config| {
                    config.redstone = config.redstone.next();
                    true
                }),
                PORT_CLEAR => destructor::update(
                    ctx.world,
                    session.site,
                    destructor::Destructor::clear_filters,
                ),
                tag if (REMOVE_FILTER..REMOVE_FILTER + destructor::FILTER_SLOTS as u64)
                    .contains(&tag) =>
                {
                    cursor_ghost(&api, &ctx).is_some_and(|held| {
                        destructor::update(ctx.world, session.site, |config| {
                            config.set_ghost(
                                (tag - REMOVE_FILTER) as usize,
                                held.as_ref(),
                                Some(api.fluid_registration),
                            )
                        })
                    })
                }
                tag if (REMOVE_UPGRADE..REMOVE_UPGRADE + destructor::UPGRADE_SLOTS as u64)
                    .contains(&tag) =>
                {
                    let prepared = settings::prepare::<destructor::Destructor, _>(
                        ctx.world,
                        session.site,
                        |config| {
                            let index = (tag - REMOVE_UPGRADE) as usize;
                            (index < config.upgrades.len()).then(|| config.upgrades.remove(index))
                        },
                    );
                    if let Some((snapshot, replacement, upgrade)) = prepared {
                        if player_storage::receive(
                            api,
                            &ctx.player,
                            ctx.world,
                            session.site,
                            &snapshot,
                            &replacement,
                            &upgrade.raw,
                        ) {
                            true
                        } else {
                            ctx.player
                                .action_bar("Upgrade delivery unavailable; Destructor unchanged");
                            false
                        }
                    } else {
                        false
                    }
                }
                _ => false,
            };
            if changed {
                let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
            }
        }
        Role::Wireless => {
            if ctx.tag == PORT_POWER
                && wireless::update(ctx.world, session.site, |transmitter| {
                    transmitter.redstone = transmitter.redstone.next();
                    true
                })
            {
                let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
            } else if (REMOVE_UPGRADE..REMOVE_UPGRADE + 4).contains(&ctx.tag) {
                let index = (ctx.tag - REMOVE_UPGRADE) as usize;
                let prepared = settings::prepare::<wireless::Transmitter, _>(
                    ctx.world,
                    session.site,
                    |state| (index < state.upgrades.len()).then(|| state.upgrades.remove(index)),
                );
                if let Some((snapshot, replacement, upgrade)) = prepared {
                    if player_storage::receive(
                        api,
                        &ctx.player,
                        ctx.world,
                        session.site,
                        &snapshot,
                        &replacement,
                        &upgrade.raw,
                    ) {
                        let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
                    } else {
                        ctx.player
                            .action_bar("Upgrade delivery unavailable; transmitter unchanged");
                    }
                }
            }
        }
        Role::External => {
            if let Some(edit) = provider_priority::Edit::read_external(&snapshot.nbt, ctx.tag) {
                edit.show(&ctx.player, ctx.world, session.site);
                return;
            }
            let changed = match ctx.tag {
                EXTERNAL_ALLOW => transfer::update_external(ctx.world, session.site, |policy| {
                    policy.allowlist = !policy.allowlist;
                    true
                }),
                EXTERNAL_INSERT => transfer::update_external(ctx.world, session.site, |policy| {
                    policy.can_insert = !policy.can_insert;
                    true
                }),
                EXTERNAL_EXTRACT => transfer::update_external(ctx.world, session.site, |policy| {
                    policy.can_extract = !policy.can_extract;
                    true
                }),
                EXTERNAL_PRIORITY_UP | EXTERNAL_PRIORITY_DOWN => {
                    transfer::update_external(ctx.world, session.site, |policy| {
                        let step = if ctx.tag == EXTERNAL_PRIORITY_UP {
                            1
                        } else {
                            -1
                        };
                        let priority = policy.insert_priority.wrapping_add(step);
                        policy.insert_priority = priority;
                        policy.extract_priority = priority;
                        true
                    })
                }
                EXTERNAL_POWER => transfer::update_external(ctx.world, session.site, |policy| {
                    policy.redstone = policy.redstone.next();
                    true
                }),
                EXTERNAL_FUZZY => transfer::update_external(ctx.world, session.site, |policy| {
                    policy.fuzzy = !policy.fuzzy;
                    true
                }),
                EXTERNAL_RESOURCE => transfer::update_external(ctx.world, session.site, |policy| {
                    policy.fluid_edit = !policy.fluid_edit;
                    true
                }),
                EXTERNAL_CLEAR => transfer::update_external(ctx.world, session.site, |policy| {
                    policy.clear_filters()
                }),
                tag if (REMOVE_FILTER..REMOVE_FILTER + transfer::FILTER_SLOTS as u64)
                    .contains(&tag) =>
                {
                    cursor_ghost(&api, &ctx).is_some_and(|held| {
                        transfer::update_external(ctx.world, session.site, |policy| {
                            policy.set_filter((tag - REMOVE_FILTER) as usize, held.as_ref())
                        })
                    })
                }
                _ => false,
            };
            if changed {
                let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
            }
        }
        _ => {}
    }
}

/// Process one real queued recipe per Autocrafter tick. The pending job is
/// marked in-flight and saved *before* any storage change. This prevents an
/// uncertain crash from automatically replaying an already-produced result.
/// It is a conservative stop, not a cross-block crash-durable transaction.
/// The network's digital storage (drives, then Storage Blocks) as the root
/// storage autocrafting tasks extract from and insert into.
struct Digital<'a> {
    api: Runtime,
    world: World<'a>,
    net: &'a Network,
}

impl Digital<'_> {
    fn change(&self, item: &Stack, amount: u64, insert: bool) -> u64 {
        let mut done = 0u64;
        let Some(targets) = storage_policy::targets(self.api, self.world, self.net, insert) else {
            return 0;
        };
        for target in targets {
            while done < amount {
                let want = u32::try_from(amount - done).unwrap_or(u32::MAX);
                let moved = target.move_items(self.world, item, want, insert).accepted;
                if moved == 0 {
                    break;
                }
                done += u64::from(moved);
            }
        }
        done
    }
    fn stored(&self) -> Option<task::List<autocrafting::Resource>> {
        let mut list = task::List::default();
        for target in storage_policy::targets(self.api, self.world, self.net, false)? {
            if target.policy.access == storage_policy::Access::Insert {
                continue;
            }
            for record in target.records(self.world)? {
                list.add(&autocrafting::Resource::Item(record.sample), record.count);
            }
            for record in target.fluid_records(self.world)? {
                list.add(
                    &autocrafting::Resource::Fluid(record.resource),
                    record.amount,
                );
            }
        }
        fluid_processing::physical_contents(self.api, self.world, self.net, &mut list);
        Some(list)
    }
}

impl task::Storage<autocrafting::Resource> for Digital<'_> {
    fn extract(&mut self, resource: &autocrafting::Resource, amount: u64) -> u64 {
        match resource {
            autocrafting::Resource::Item(item) => self.change(item, amount, false),
            autocrafting::Resource::Fluid(_) => 0,
        }
    }
    fn insert(&mut self, resource: &autocrafting::Resource, amount: u64) -> u64 {
        match resource {
            autocrafting::Resource::Item(item) => self.change(item, amount, true),
            autocrafting::Resource::Fluid(_) => 0,
        }
    }
}

/// Crafting patterns have no external sinks.
struct NoSinks;

impl task::Sinks<autocrafting::Resource> for NoSinks {
    fn count(&mut self, _: &task::Layout<autocrafting::Resource>) -> usize {
        0
    }
    fn insert(
        &mut self,
        _: &task::Layout<autocrafting::Resource>,
        _: usize,
        _: &[(autocrafting::Resource, u64)],
        _: bool,
    ) -> task::SinkResult {
        task::SinkResult::Skipped
    }
    fn id(&mut self, _: &task::Layout<autocrafting::Resource>, _: usize) -> u64 {
        0
    }
    fn received(&mut self, _: &task::Layout<autocrafting::Resource>, _: u64) {}
}

/// The network's `PatternRepository`: every Autocrafter's patterns (crafting
/// ones only while their recipe still matches), with the Autocrafter providing
/// each. It is also the `ExternalPatternSinkProvider`: a processing pattern's
/// sinks are the containers its Autocrafters face.
struct Patterns<'a> {
    api: Runtime,
    world: World<'a>,
    layouts: Vec<task::Layout<autocrafting::Resource>>,
    providers: Vec<Pos>,
    mappings: Vec<Option<task::MappingId>>,
    priorities: Vec<i32>,
    /// Admitted steps at the exact provider's current phase.
    speeds: Vec<u32>,
}

impl task::Repository<autocrafting::Resource> for Patterns<'_> {
    fn by_output(&self, resource: &autocrafting::Resource) -> Vec<usize> {
        provider_priority::ordered(
            &self.priorities,
            (0..self.layouts.len()).filter(|&index| {
                self.layouts[index]
                    .outputs
                    .iter()
                    .any(|(output, _)| output == resource)
            }),
        )
    }
    fn layout(&self, pattern: usize) -> &task::Layout<autocrafting::Resource> {
        &self.layouts[pattern]
    }
    fn mapping(&self, pattern: usize) -> Option<task::MappingId> {
        self.mappings[pattern]
    }
}

impl Patterns<'_> {
    /// An installed card uses the exact provider's own phase and upgrades.
    fn steps(&self, pattern: &task::TaskPattern<autocrafting::Resource>) -> u32 {
        self.layouts
            .iter()
            .enumerate()
            .find_map(|(index, candidate)| {
                if candidate != &pattern.layout
                    || pattern.mapping.is_some() && pattern.mapping != self.mappings[index]
                {
                    return None;
                }
                Some(self.speeds[index])
            })
            .unwrap_or(0)
    }
    fn sink(&self, layout: &task::Layout<autocrafting::Resource>, sink: usize) -> Option<Pos> {
        self.layouts
            .iter()
            .zip(&self.providers)
            .filter(|(candidate, _)| *candidate == layout)
            .nth(sink)
            .map(|(_, site)| *site)
    }
}

/// Packs an Autocrafter position into a sink id.
fn sink_id(site: Pos) -> u64 {
    (u64::from(site.x as u32) << 32) ^ (u64::from(site.y as u32) << 16) ^ u64::from(site.z as u32)
}

impl task::Sinks<autocrafting::Resource> for Patterns<'_> {
    fn count(&mut self, layout: &task::Layout<autocrafting::Resource>) -> usize {
        self.layouts
            .iter()
            .filter(|candidate| *candidate == layout)
            .count()
    }
    /// Legacy sink compatibility for machines without an exact staged plan.
    /// The released whole-vector transaction is used whenever the order and
    /// physical receivers can use our guarded item/measured executor.
    fn insert(
        &mut self,
        layout: &task::Layout<autocrafting::Resource>,
        sink: usize,
        resources: &[(autocrafting::Resource, u64)],
        simulate: bool,
    ) -> task::SinkResult {
        let Some(site) = self
            .sink(layout, sink)
            .and_then(|provider| chaining_root(self.api, self.world, provider))
        else {
            return task::SinkResult::Skipped;
        };
        if fluid_processing::guard_ordinary(self.api, self.world, site, resources) {
            return task::SinkResult::Skipped;
        }
        let Some(container) = sink_container(self.api, self.world, site) else {
            return task::SinkResult::Skipped;
        };
        let Some(mut autocrafter) = autocrafting::load(self.world, site) else {
            return task::SinkResult::Skipped;
        };
        if autocrafter.locked {
            return task::SinkResult::Locked;
        }
        let mut result = task::SinkResult::Accepted;
        for (resource, amount) in resources {
            let Some(item) = resource.item() else {
                return task::SinkResult::Rejected;
            };
            let mut left = *amount;
            while left > 0 {
                let count = left.min(u64::from(STACK_CHUNK)) as u32;
                let Some(stack) = item.with_count(count) else {
                    return task::SinkResult::Rejected;
                };
                match container.insert_stacked(&stack, simulate) {
                    Some(remainder) if remainder.is_empty() => left -= u64::from(count),
                    _ => {
                        result = task::SinkResult::Rejected;
                        break;
                    }
                }
            }
            if result != task::SinkResult::Accepted {
                break;
            }
        }
        let (api, world) = (self.api, self.world);
        if !simulate
            && result == task::SinkResult::Accepted
            && autocrafter.accepted(|| machine_empty(api, world, site))
        {
            save_lock(world, site, &autocrafter);
        }
        result
    }
    fn id(&mut self, layout: &task::Layout<autocrafting::Resource>, sink: usize) -> u64 {
        self.sink(layout, sink).map_or(0, sink_id)
    }
    fn details(
        &mut self,
        layout: &task::Layout<autocrafting::Resource>,
        sink: usize,
    ) -> Option<task::SinkDetails<autocrafting::Resource>> {
        let provider = self.sink(layout, sink)?;
        let (root, chain) =
            network::chain_status(|at| loaded_node(self.api, self.world, at), provider);
        if chain == network::ChainStatus::Unresolved {
            return None;
        }
        let machine = loaded_node(self.api, self.world, root)
            .ok()
            .flatten()
            .and_then(|node| network::neighbor(root, node.face))?;
        self.world.block_entity(machine)?;
        let mut state = [content::UNLOADED_STATE];
        if !self.world.read(&[machine], &mut state) {
            return None;
        }
        let stack = Stack::of(&self.api.content.block_item(state[0])?)?;
        Some(task::SinkDetails {
            name: autocrafter_name(self.api, self.world, root, chain),
            stack: autocrafting::Resource::Item(stack),
        })
    }
    fn received(&mut self, layout: &task::Layout<autocrafting::Resource>, sink: u64) {
        let Some(site) = (0..self.count(layout))
            .filter_map(|index| self.sink(layout, index))
            .find(|site| sink_id(*site) == sink)
        else {
            return;
        };
        if let Some(site) = chaining_root(self.api, self.world, site)
            && let Some(mut autocrafter) = autocrafting::load(self.world, site)
            && autocrafter.received()
        {
            save_lock(self.world, site, &autocrafter);
        }
    }
}

/// Resolve the live machine-side Autocrafter rather than the pattern owner.
/// The provider remains the owner of its patterns, speed, tasks and saved
/// sink id; accepts and completion notifications delegate to the root.
fn chaining_root(api: Runtime, world: World<'_>, provider: Pos) -> Option<Pos> {
    network::chaining_root(|at| loaded_node(api, world, at), provider)
}

fn loaded_node(api: Runtime, world: World<'_>, at: Pos) -> Result<Option<network::Node>, ()> {
    let mut state = [content::UNLOADED_STATE];
    if !world.read(&[at], &mut state) || state[0] == content::UNLOADED_STATE {
        return Err(());
    }
    Ok(blocks::node(api.content, state[0]).map(|mut node| {
        if node.role == Role::Relay {
            node.relay_open = relay::open(world, at);
        }
        node
    }))
}

/// The released physical screen keeps the whole persisted display component, not
/// just its literal text. Submenus and wireless remotes have their own titles.
fn device_title_component(nbt: &[u8]) -> Option<Vec<u8>> {
    let mut root: HashMap<String, fastnbt::Value> = fastnbt::from_bytes(nbt).ok()?;
    let name = root.remove("CustomName")?;
    match &name {
        fastnbt::Value::String(s) if !s.is_empty() => {}
        fastnbt::Value::Compound(c) if !c.is_empty() => {}
        fastnbt::Value::List(parts) if !parts.is_empty() => {}
        _ => return None,
    }
    let value = fastnbt::to_bytes(&HashMap::from([("title", name)])).ok()?;
    (value.len() <= moddedmc_api::abi::MAX_MENU_VALIDITY_CONTEXT).then_some(value)
}

fn block_custom_name(nbt: &[u8]) -> Option<String> {
    let root: HashMap<String, fastnbt::Value> = fastnbt::from_bytes(nbt).ok()?;
    match root.get("CustomName")? {
        fastnbt::Value::String(name) => Some(name.clone()),
        fastnbt::Value::Compound(component) => match component.get("text")? {
            fastnbt::Value::String(name) => Some(name.clone()),
            _ => None,
        },
        _ => None,
    }
}

/// A chain member takes its display name from the machine-side provider.
fn autocrafter_name(
    api: Runtime,
    world: World<'_>,
    root: Pos,
    chain: network::ChainStatus,
) -> String {
    let fallback = || "Autocrafter".to_owned();
    if let Some(name) = world
        .block_entity(root)
        .and_then(|nbt| block_custom_name(&nbt))
    {
        return name;
    }
    if chain == network::ChainStatus::Unresolved {
        return fallback();
    }
    let Some(machine) = loaded_node(api, world, root)
        .ok()
        .flatten()
        .and_then(|node| network::neighbor(root, node.face))
    else {
        return fallback();
    };
    let Some(nbt) = world.block_entity(machine) else {
        return fallback();
    };
    if let Some(name) = block_custom_name(&nbt) {
        return name;
    }
    let mut state = [content::UNLOADED_STATE];
    if !world.read(&[machine], &mut state) {
        return fallback();
    }
    api.content
        .block_item(state[0])
        .and_then(|id| Stack::of(&id))
        .map_or_else(fallback, |item| item.sort_name())
}

/// The container an Autocrafter faces, through the face touching it.
fn sink_container<'w>(
    api: Runtime,
    world: World<'w>,
    site: Pos,
) -> Option<containers::Container<'w>> {
    let mut state = [content::UNLOADED_STATE];
    if !world.read(&[site], &mut state) {
        return None;
    }
    let target =
        blocks::kind(api.content, state[0]).and_then(|(_, face)| transfer::endpoint(site, face))?;
    item_exchange::ExternalSlots::readable(api, world, target)?;
    api.containers.at(world, target.pos, target.face)
}

/// `sink.isEmpty()`; `None` without a sink.
fn machine_empty(api: Runtime, world: World<'_>, site: Pos) -> Option<bool> {
    let node = loaded_node(api, world, site).ok()??;
    let target = transfer::endpoint(site, node.face)?;
    if loaded_node(api, world, target.pos)
        .ok()
        .flatten()
        .is_some_and(|node| node.role == Role::Interface)
    {
        // Fabric exposes the Interface's same nine real export cells to its
        // item and fluid handlers; ghost requests and upgrades aren't stock.
        return settings::load::<interface::Interface>(world, target.pos)
            .map(|interface| interface.stock.iter().all(Option::is_none));
    }
    item_exchange::ExternalSlots::readable(api, world, target)?;
    let item_empty = api
        .containers
        .at(world, target.pos, target.face)
        .and_then(|container| {
            container
                .slots()
                .map(|count| (0..count).all(|s| container.stack(s).is_none()))
        });
    if item_empty == Some(false) {
        return item_empty;
    }
    // Legacy ID-only handlers suppress component-bearing fluid entirely.
    // The real typed stock must keep an Empty-mode machine locked.
    let fluid_empty = fluid_storage::external_tanks(world, target)
        .filter(|tanks| !tanks.is_empty())
        .map(|tanks| tanks.iter().all(|tank| tank.amount == 0));
    fluid_empty.or(item_empty)
}

/// Saves only the lock fields, so a task owner holding an older copy of the
/// same Autocrafter keeps them when it saves its tasks.
fn save_lock(world: World<'_>, site: Pos, state: &autocrafting::Autocrafter) {
    if autocrafting::update(world, site, |saved| {
        saved.locked = state.locked;
        saved.was_powered = state.was_powered;
        Some(())
    })
    .is_none()
    {
        moddedmc_api::error("refinedstorage: Autocrafter lock state could not be saved");
    }
}

fn resource_list<'s>(
    stacks: impl Iterator<Item = &'s Stack>,
) -> Vec<(autocrafting::Resource, u64)> {
    stacks
        .map(|stack| {
            (
                autocrafting::Resource::Item(stack.clone()),
                u64::from(stack.count),
            )
        })
        .collect::<task::List<_>>()
        .entries()
        .to_vec()
}

fn pattern_layout(
    api: Runtime,
    world: World<'_>,
    pattern: &autocrafting::Installed,
) -> Option<task::Layout<autocrafting::Resource>> {
    match pattern {
        autocrafting::Installed::Crafting(pattern) => {
            let selected = selected_matching_recipe(api.crafting, world, &pattern.grid)?;
            if !pattern.matches(&selected) {
                return None;
            }
            let placement = pattern.grid.placement(api.crafting, world, &selected)?;
            let byproducts: Vec<_> = craft::Pattern::placement_remainders(&placement)?
                .into_iter()
                .flatten()
                .collect();
            let mut ingredients = Vec::new();
            for (index, slot) in pattern.grid.slots.iter().enumerate() {
                let Some(slot) = slot else { continue };
                let inputs = if pattern.grid.fuzzy
                    && matches!(
                        selected.serializer.as_str(),
                        "minecraft:crafting_shaped" | "minecraft:crafting_shapeless"
                    ) {
                    placement
                        .cells
                        .get(index)?
                        .alternatives
                        .iter()
                        .map(|id| Stack::of(id).map(autocrafting::Resource::Item))
                        .collect::<Option<Vec<_>>>()?
                } else {
                    // Special recipes have no placement ingredient metadata.
                    vec![autocrafting::Resource::Item(slot.clone())]
                };
                if inputs.is_empty() {
                    return None;
                }
                ingredients.push(task::Ingredient { amount: 1, inputs });
            }
            Some(task::Layout {
                ingredients,
                outputs: resource_list(std::iter::once(&pattern.result)),
                byproducts: resource_list(byproducts.iter()),
                external: false,
            })
        }
        autocrafting::Installed::Processing(pattern) => {
            // Item-fed machines can return fluid. Only reject a fluid supplier
            // with no paid input rather than silently dropping its layout.
            if pattern.inputs.iter().all(Option::is_none)
                && pattern
                    .outputs
                    .iter()
                    .flatten()
                    .any(|sample| matches!(sample, processing::Sample::Fluid { .. }))
            {
                return None;
            }
            Some(task::Layout {
                ingredients: pattern
                    .inputs
                    .iter()
                    .enumerate()
                    .filter_map(|(index, sample)| sample.as_ref().map(|sample| (index, sample)))
                    .map(|(index, sample)| {
                        let (key, amount) = sample.task_amount()?;
                        let inputs = match key {
                            autocrafting::Resource::Item(_) => pattern
                                .ingredient_inputs(index, api.tags)
                                .into_iter()
                                .map(autocrafting::Resource::Item)
                                .collect(),
                            key @ autocrafting::Resource::Fluid(_) => vec![key],
                        };
                        Some(task::Ingredient { amount, inputs })
                    })
                    .collect::<Option<Vec<_>>>()?,
                outputs: pattern
                    .outputs
                    .iter()
                    .flatten()
                    .map(processing::Sample::task_amount)
                    .collect::<Option<Vec<_>>>()?,
                byproducts: Vec::new(),
                external: true,
            })
        }
        // `PatternResolver` resolves both against the current recipes each time.
        autocrafting::Installed::Stonecutter(pattern) => {
            stonecutter_results(api, world, &pattern.input)?
                .iter()
                .any(|result| {
                    result.same_item(&pattern.output) && result.count == pattern.output.count
                })
                .then(|| single_layout([&pattern.input], &pattern.output))
        }
        autocrafting::Installed::SmithingTable(pattern) => {
            let [template, base, addition] = pattern.inputs();
            let result = api
                .crafting
                .smithing_result(world, &template.raw, &base.raw, &addition.raw)
                .and_then(|result| Stack::parse(&result))?;
            (result.same_item(&pattern.result) && result.count == pattern.result.count)
                .then(|| single_layout(pattern.inputs(), &pattern.result))
        }
    }
}

/// One of each input makes `output`, as the source's stonecutter and smithing
/// table patterns lay out.
fn single_layout<const N: usize>(
    inputs: [&Stack; N],
    output: &Stack,
) -> task::Layout<autocrafting::Resource> {
    task::Layout {
        ingredients: inputs
            .into_iter()
            .map(|input| task::Ingredient {
                amount: 1,
                inputs: vec![autocrafting::Resource::Item(input.clone())],
            })
            .collect(),
        outputs: resource_list(std::iter::once(output)),
        byproducts: Vec::new(),
        external: false,
    }
}

/// The Pattern Grid's `PatternType`: processing while the processing editor is on.
fn pattern_type(world: World<'_>, site: Pos) -> Option<special::PatternType> {
    if processing::load_editor(world, site)?.enabled {
        return Some(special::PatternType::Processing);
    }
    Some(special::load(world, site)?.pattern_type)
}

/// `PatternTypeButton`: steps to the next type.
fn cycle_pattern_type(world: World<'_>, site: Pos) -> bool {
    let Some(next) = pattern_type(world, site).map(special::PatternType::next) else {
        return false;
    };
    processing::update_editor(world, site, |editor| {
        editor.enabled = next == special::PatternType::Processing;
        Some(())
    })
    .is_some()
        && special::update(world, site, |editor| {
            editor.pattern_type = next;
            true
        })
}

/// Slot 48 shows the type the button switches to.
fn pattern_type_button(
    current: special::PatternType,
    slots: &mut [Option<Vec<u8>>],
    controls: &mut Vec<Control>,
) {
    let next = current.next();
    slots[48] =
        Stack::of(next.icon()).and_then(|icon| decorated(&icon, Some(next.name()), &[], false));
    controls.push(Control {
        slot: 48,
        tag: PROCESSING_TOGGLE_MODE,
    });
}

/// Grid catalogue entries per page; the Pattern Grid's editors other than
/// crafting take the top two rows.
fn per_page(role: Role, pattern_type: special::PatternType) -> usize {
    if pattern_type == special::PatternType::Processing {
        23
    } else if pattern_type != special::PatternType::Crafting {
        26
    } else if matches!(role, Role::CraftingGrid | Role::PatternGrid) {
        34
    } else {
        PER_PAGE
    }
}

/// The smithing table's result for the editor's three inputs.
fn smithing_result(
    api: Runtime,
    world: World<'_>,
    inputs: &[Option<Stack>; special::SMITHING_SLOTS],
) -> Option<Stack> {
    let [Some(template), Some(base), Some(addition)] = inputs else {
        return None;
    };
    api.crafting
        .smithing_result(world, &template.raw, &base.raw, &addition.raw)
        .and_then(|result| Stack::parse(&result))
}

/// The stonecutter or smithing table pattern the editor would encode.
fn special_pattern(
    api: Runtime,
    world: World<'_>,
    editor: &special::Editor,
) -> Option<autocrafting::Installed> {
    let pattern = match editor.pattern_type {
        special::PatternType::Stonecutter => {
            autocrafting::Installed::Stonecutter(special::StonecutterPattern {
                input: editor.stonecutter_input.clone()?,
                output: editor.stonecutter_output.clone()?,
            })
        }
        special::PatternType::SmithingTable => {
            let [Some(template), Some(base), Some(addition)] = editor.smithing.clone() else {
                return None;
            };
            autocrafting::Installed::SmithingTable(special::SmithingPattern {
                result: smithing_result(api, world, &editor.smithing)?,
                template,
                base,
                addition,
            })
        }
        special::PatternType::Crafting | special::PatternType::Processing => return None,
    };
    pattern_layout(api, world, &pattern).map(|_| pattern)
}

/// The stonecutter's results for one input, in recipe order.
fn stonecutter_results(api: Runtime, world: World<'_>, input: &Stack) -> Option<Vec<Stack>> {
    Some(
        api.crafting
            .stonecutting_results(world, &input.raw, moddedmc_api::abi::MAX_CRAFTING_CHOICES)?
            .iter()
            .filter_map(|result| Stack::parse(result))
            .collect(),
    )
}

/// Every resource the network's patterns output, once each.
fn craftable(api: Runtime, world: World<'_>, net: &Network) -> Vec<Stack> {
    let mut outputs: Vec<Stack> = Vec::new();
    for layout in patterns(api, world, net, true).layouts {
        for (item, _) in layout.outputs {
            if let autocrafting::Resource::Item(item) = item
                && !outputs.iter().any(|output| output.same_item(&item))
            {
                outputs.push(item);
            }
        }
    }
    outputs
}

/// Builds the repository; `crafting` false keeps only processing patterns, which
/// are all sink lookups need; the other recipe checks are not free.
fn patterns<'a>(api: Runtime, world: World<'a>, net: &Network, crafting: bool) -> Patterns<'a> {
    let mut repository = Patterns {
        api,
        world,
        layouts: Vec::new(),
        providers: Vec::new(),
        mappings: Vec::new(),
        priorities: Vec::new(),
        speeds: Vec::new(),
    };
    for site in autocrafters(net) {
        let Some(snapshot) = world.entity_snapshot(site) else {
            continue;
        };
        let Some(state) = autocrafting::from_nbt(&snapshot.nbt) else {
            continue;
        };
        if state.patterns.is_empty()
            || (state.redstone != storage_policy::Redstone::Ignore
                && !state.enabled(world.has_neighbor_signal(site)))
        {
            continue;
        }
        let phase = if api.local_provider_ticks {
            provider_clock::phase(world, site, snapshot.incarnation)
        } else {
            moddedmc_api::tick_count()
        };
        let steps = if phase.is_multiple_of(state.tick_rate()) {
            state.steps()
        } else {
            0
        };
        for pattern in &state.patterns {
            if !crafting && !matches!(&pattern.recipe, autocrafting::Installed::Processing(_)) {
                continue;
            }
            if let Some(layout) = pattern_layout(api, world, pattern) {
                repository.layouts.push(layout);
                repository.providers.push(site);
                repository.mappings.push(pattern.mapping);
                repository.priorities.push(state.priority);
                repository.speeds.push(steps);
            }
        }
    }
    repository
}

/// Held-player insertion follows RootStorageImpl's before/after listener
/// ordering. Each child task claim or physical digital storage write commits
/// with the selected player slot. A later rejected participant cannot debit
/// the remainder of the original stack.
fn network_insert_held(
    api: Runtime,
    ctx: &UseBlock<'_>,
    net: &Network,
    item: &Stack,
    actor: &str,
) -> (u32, u32) {
    let Some(mut held) = player_storage::HeldDebit::new(ctx, item) else {
        return (0, 0);
    };
    network_insert_debit(api, ctx.world, net, item, actor, &mut held)
}

fn network_insert_debit(
    api: Runtime,
    world: World<'_>,
    net: &Network,
    item: &Stack,
    actor: &str,
    held: &mut player_storage::HeldDebit<'_>,
) -> (u32, u32) {
    let Some(targets) = storage_policy::targets(api, world, net, true) else {
        return (0, 0);
    };
    let key = autocrafting::Resource::Item(item.clone());
    let mut stored = 0;
    let mut voided = 0;
    'transfer: {
        if !claim_outputs(
            world,
            net,
            &key,
            held.remaining(),
            |site, snapshot, replacement, amount| {
                held.commit(api, site, &snapshot, &replacement, amount)
            },
        ) {
            break 'transfer;
        }
        let external = transfer::external_connections(world, net, true);
        for provider in transfer::providers(&external, &targets, true) {
            if held.remaining() == 0 {
                break;
            }
            match provider {
                transfer::Provider::Physical(endpoint, policy) => {
                    if policy.permits_item(item, true) {
                        let before = held.remaining();
                        let can_continue = held.deposit_native(api, endpoint);
                        stored += before - held.remaining();
                        if !can_continue {
                            break;
                        }
                    }
                }
                transfer::Provider::Digital(target) => {
                    let Some((snapshot, replacement, moved)) =
                        target.prepare_move_as(world, item, held.remaining(), true, Some(actor))
                    else {
                        continue;
                    };
                    if !held.commit(api, target.site, &snapshot, &replacement, moved.accepted) {
                        break;
                    }
                    stored += moved.stored;
                    voided += moved.accepted - moved.stored;
                }
            }
        }
    }
    notify_inserted(world, net, &key, stored);
    (item.count - held.remaining(), voided)
}

/// Child results belong to their waiting task before storage sees the remainder.
fn claim_outputs(
    world: World<'_>,
    net: &Network,
    key: &autocrafting::Resource,
    mut remaining: u32,
    mut commit: impl FnMut(Pos, moddedmc_api::content::EntitySnapshot, Vec<u8>, u32) -> bool,
) -> bool {
    for site in autocrafters(net) {
        let amount = u64::from(remaining);
        if amount == 0 {
            break;
        }
        let Some((snapshot, replacement, claimed)) =
            autocrafting::prepare_update(world, site, |state| {
                let mut claimed = 0;
                for task in &mut state.tasks {
                    claimed += task.before_insert(key, amount - claimed);
                    if claimed == amount {
                        break;
                    }
                }
                (claimed > 0).then_some(claimed as u32)
            })
        else {
            continue;
        };
        if !commit(site, snapshot, replacement, claimed) {
            return false;
        }
        remaining -= claimed;
    }
    true
}

fn notify_inserted(world: World<'_>, net: &Network, key: &autocrafting::Resource, stored: u32) {
    // Root output notifications acknowledge only items already in storage.
    // This is task bookkeeping, not another transfer of ownership.
    if stored > 0
        && let Some(mut waiting) = waiting_tasks(world, net)
    {
        waiting.notify(key, u64::from(stored), |task, item, left| {
            task.after_insert(item, left)
        });
        waiting.save(world);
    }
}

fn autocrafters(net: &Network) -> Vec<Pos> {
    let mut sites: Vec<Pos> = net
        .nodes
        .iter()
        .filter(|(_, node)| node.role == Role::Autocrafter)
        .map(|(&pos, _)| pos)
        .collect();
    sites.sort_by_key(|pos| (pos.x, pos.y, pos.z));
    sites
}

/// Stacks handed to a sink are at most one vanilla stack.
const STACK_CHUNK: u32 = 64;

/// The network's Autocrafters whose tasks wait for external pattern outputs:
/// the `RootStorageListener`s an insert into the network notifies.
struct Waiting {
    sites: Vec<Pos>,
    states: Vec<autocrafting::Autocrafter>,
    changed: Vec<bool>,
}

fn waiting_tasks(world: World<'_>, net: &Network) -> Option<Waiting> {
    let mut waiting = Waiting {
        sites: Vec::new(),
        states: Vec::new(),
        changed: Vec::new(),
    };
    for site in autocrafters(net) {
        let Some(state) = autocrafting::load(world, site) else {
            continue;
        };
        let waits = state.tasks.iter().flat_map(|task| &task.patterns).any(|pattern| {
            matches!(&pattern.progress, task::Progress::External(external) if !external.expected_outputs.is_empty())
        });
        if waits {
            waiting.sites.push(site);
            waiting.states.push(state);
            waiting.changed.push(false);
        }
    }
    (!waiting.sites.is_empty()).then_some(waiting)
}

impl Waiting {
    fn typed_child_items(&self) -> std::collections::HashMap<&str, Vec<&autocrafting::Resource>> {
        let mut wanted = std::collections::HashMap::<_, Vec<_>>::new();
        for state in &self.states {
            for task in state.tasks.iter().filter(|task| {
                !task.cancelled && (task.guarded_items || fluid_processing::uses_fluid(task))
            }) {
                for pattern in task.patterns.iter().filter(|pattern| !pattern.root) {
                    if let task::Progress::External(work) = &pattern.progress {
                        for (key, _) in work.expected_outputs.entries() {
                            if pattern.claimable_output(key) > 0
                                && let autocrafting::Resource::Item(item) = key
                            {
                                wanted.entry(item.id.as_str()).or_default().push(key);
                            }
                        }
                    }
                }
            }
        }
        wanted
    }

    fn guarded_output(&self, key: &autocrafting::Resource, root: bool) -> bool {
        self.states
            .iter()
            .flat_map(|state| &state.tasks)
            .any(|task| {
                (task.guarded_items || fluid_processing::uses_fluid(task))
                    && (root || !task.cancelled)
                    && task
                        .patterns
                        .iter()
                        .any(|pattern| pattern.root == root && pattern.claimable_output(key) > 0)
            })
    }

    fn notify(
        &mut self,
        item: &autocrafting::Resource,
        amount: u64,
        claim: impl Fn(&mut task::Task<autocrafting::Resource>, &autocrafting::Resource, u64) -> u64,
    ) -> u64 {
        let mut claimed = 0;
        for (state, changed) in self.states.iter_mut().zip(&mut self.changed) {
            for task in &mut state.tasks {
                let got = claim(task, item, amount - claimed);
                if got > 0 {
                    *changed = true;
                    claimed += got;
                }
                if claimed == amount {
                    return claimed;
                }
            }
        }
        claimed
    }
    fn save(self, world: World<'_>) {
        for ((site, state), changed) in self.sites.into_iter().zip(self.states).zip(self.changed) {
            if changed
                && autocrafting::update(world, site, |saved| {
                    saved.tasks = state.tasks;
                    Some(())
                })
                .is_none()
            {
                moddedmc_api::error("refinedstorage: Autocrafter task progress could not be saved");
            }
        }
    }
}

/// An Importer's moves into the network, with `RootStorageImpl.insert`'s
/// listeners: tasks first take outputs of their non-root external patterns
/// straight from the source, then count root outputs that went in.
struct Intercepting<'a, 'w> {
    live: transfer::Live<'w>,
    api: Runtime,
    waiting: &'a mut Waiting,
}

impl transfer::Slots for Intercepting<'_, '_> {
    fn size(&mut self, endpoint: transfer::Endpoint) -> Option<u32> {
        self.live.size(endpoint)
    }
    fn stack(&mut self, endpoint: transfer::Endpoint, slot: u32) -> Option<Vec<u8>> {
        self.live.stack(endpoint, slot)
    }
    fn transfer(
        &mut self,
        source: transfer::Endpoint,
        slot: u32,
        expected: &[u8],
        target: transfer::Endpoint,
        target_slot: u32,
        amount: u32,
    ) -> u32 {
        let Some(stack) = Stack::parse(expected) else {
            return 0;
        };
        let item = autocrafting::Resource::Item(stack.clone());
        let mut intercepted = 0;
        if let Some(container) = self
            .api
            .containers
            .at(self.live.world, source.pos, source.face)
            && self.live.stack(source, slot).as_deref() == Some(expected)
        {
            let available = container
                .extract(slot, amount, true)
                .and_then(|taken| Stack::parse(&taken))
                .filter(|taken| taken.same_item(&stack))
                .map_or(0, |taken| taken.count);
            let claimed = self
                .waiting
                .notify(&item, u64::from(available), |task, item, left| {
                    task.before_insert(item, left)
                });
            if claimed > 0 {
                let claimed = u32::try_from(claimed).unwrap_or(u32::MAX);
                intercepted = container
                    .extract(slot, claimed, false)
                    .and_then(|taken| Stack::parse(&taken))
                    .map_or(0, |taken| taken.count);
                if intercepted != claimed {
                    moddedmc_api::error(
                        "refinedstorage: intercepted autocrafting output changed while it was taken",
                    );
                }
            }
        }
        let rest = amount.saturating_sub(intercepted);
        if rest == 0 {
            return intercepted;
        }
        let Some(current) = self.live.stack(source, slot) else {
            return intercepted;
        };
        let moved = self
            .live
            .transfer(source, slot, &current, target, target_slot, rest);
        if moved > 0 {
            self.waiting
                .notify(&item, u64::from(moved), |task, item, left| {
                    task.after_insert(item, left)
                });
        }
        intercepted + moved
    }
}

/// Requests one craft of an installed pattern's result as a v3.2.1 task,
/// owned by the Autocrafter that provides the chosen root pattern.
fn request_autocraft(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    index: usize,
) -> Result<(), &'static str> {
    let unavailable = "Autocrafter unavailable";
    let pattern = autocrafting::load(world, site)
        .and_then(|state| state.patterns.get(index).cloned())
        .ok_or(unavailable)?;
    let (result, amount) = pattern.result_resource().ok_or(unavailable)?;
    request::start_resource(api, world, site, result, amount)
}

/// `PatternProviderNetworkNode.doWork`: step this Autocrafter's tasks once.
fn run_autocrafter(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    net: &Network,
    mut state: autocrafting::Autocrafter,
) {
    let powered = world.has_neighbor_signal(site);
    if state.update_locked(powered, || machine_empty(api, world, site)) {
        save_lock(world, site, &state);
    }
    if state.tasks.is_empty() || !state.enabled(powered) {
        return;
    }
    let mut storage = Digital { api, world, net };
    let mut tasks = state.tasks;
    let admitted_orders = fluid_processing::guarded_orders(api, world, net, &tasks);
    let guarded = |task: &task::Task<autocrafting::Resource>| {
        admitted_orders.contains(&task.id)
            || fluid_processing::guarded(task, !net.external.is_empty())
    };
    let has_guarded = tasks.iter().any(guarded);
    // Sinks are needed to send an iteration or to report a received one.
    let sends = tasks
        .iter()
        .filter(|task| !guarded(task))
        .flat_map(|task| &task.patterns)
        .any(|pattern| {
            matches!(&pattern.progress, task::Progress::External(external)
            if external.iterations_to_send > 0 || external.intercepted_iteration)
        });
    let mut machines = sends.then(|| patterns(api, world, net, false));
    let mut none = NoSinks;
    let sinks: &mut dyn task::Sinks<autocrafting::Resource> = match machines.as_mut() {
        Some(machines) => machines,
        None => &mut none,
    };
    let tick = moddedmc_api::tick_count();
    let mut providers = None;
    let mut steps = |pattern: &task::TaskPattern<autocrafting::Resource>| {
        // Only the old fallback schedules every provider on the same even tick.
        if !api.local_provider_ticks && !tick.is_multiple_of(2) {
            return 0;
        }
        providers
            .get_or_insert_with(|| patterns(api, world, net, true))
            .steps(pattern)
    };
    let mut changed = false;
    for task in &mut tasks {
        if !guarded(task) {
            changed |= task.step(&mut storage, sinks, &mut steps);
        }
    }
    let before = tasks.len();
    tasks.retain(|task| task.state != task::TaskState::Completed);
    if (changed || tasks.len() != before)
        && autocrafting::update(world, site, |saved| {
            saved.tasks = tasks;
            Some(())
        })
        .is_none()
    {
        moddedmc_api::error("refinedstorage: Autocrafter task progress could not be saved");
        return;
    }
    if has_guarded {
        fluid_processing::tick(api, world, site, net, &admitted_orders, &mut steps);
    }
}

/// A Receiver-side Detector starts from its paid Controller and follows
/// every admitted leaf, not only the connection which supplies the Detector.
fn receiver_detector_amount(
    api: Runtime,
    local: World<'_>,
    site: Pos,
    config: &detector::Detector,
) -> Option<u64> {
    bridge::with_receiver_device(
        api,
        local,
        site,
        Role::Detector,
        None,
        |source, root, link| {
            // External fluid providers have no universally available pure
            // remote view. Do not treat one attached to the Receiver as empty.
            if config.fluid.is_some() && !link.receiver_external(api, local, false)?.is_empty() {
                return None;
            }
            config.rooted_amount(api, source, root)
        },
    )
}

fn root_detector_amount(
    api: Runtime,
    world: World<'_>,
    (net, linked): (&Network, &[bridge::OutboundTarget]),
    config: &detector::Detector,
) -> Option<u64> {
    let amount = if let Some(resource) = &config.fluid {
        fluid_storage::network_amount(api, world, net, resource, config.fuzzy)?
    } else {
        network_amount(api, world, net, config.filter.as_ref()?, config.fuzzy)?
    };
    linked.iter().try_fold(amount, |total, target| {
        let amount = target
            .link
            .observe(|remote| config.stored_in(remote, &target.target))??;
        Some(total.saturating_add(amount))
    })
}

/// A Detector is off without a powered reachable network.
fn refresh_detector(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    state: u32,
    root: Option<(&Network, &[bridge::OutboundTarget])>,
) {
    let Some((definition, face)) = blocks::kind(api.content, state) else {
        return;
    };
    let powered = detector::load(world, site).is_some_and(|config| {
        let variants = (config.fluid.is_some() && config.fuzzy)
            .then(|| moddedmc_api::fluid_world::require_stock_variants().ok())
            .flatten();
        let amount = if config.fluid.is_some()
            && (!config.fuzzy || variants.is_some())
            && let Ok(view) = moddedmc_api::fluid_world::require_stock_view()
        {
            if let Some((root, _)) = root {
                config.rooted_fluid_amount(api, world, world, root, view, variants)
            } else {
                bridge::with_receiver_device(
                    api,
                    world,
                    site,
                    Role::Detector,
                    None,
                    |source, root, _| {
                        config.rooted_fluid_amount(api, world, source, root, view, variants)
                    },
                )
            }
        } else if let Some(root) = root {
            root_detector_amount(api, world, root, &config)
        } else {
            receiver_detector_amount(api, world, site, &config)
        };
        amount.is_some_and(|stored| config.activated(stored))
    });
    if powered != blocks::powered(api.content, state)
        && let Some(next) = blocks::state(api.content, &definition, face, powered)
    {
        world.compare_state(site, state, next);
    }
}

/// `DetectorBlock.getSignal`: 15 on every side while powered, no direct signal.
fn redstone_signal(query: &interaction::RedstoneQuery<'_>) -> u8 {
    let powered = RUNTIME.get().is_some_and(|api| {
        blocks::kind(api.content, query.state)
            .is_some_and(|(definition, _)| definition.role == Role::Detector)
            && blocks::powered(api.content, query.state)
    });
    if powered && !query.direct { 15 } else { 0 }
}

fn redstone_connects(state: u32, _direction: u8) -> bool {
    RUNTIME.get().is_some_and(|api| {
        blocks::node(api.content, state).is_some_and(|node| node.role == Role::Detector)
    })
}

fn tick(world: World<'_>, now: u64, events: &[ContentEvent]) {
    let Some(api) = RUNTIME.get().copied() else {
        return;
    };
    disk::oversized_block::tick(api, world, now);
    constructor::drop_output::tick(world, now);
    storage_monitor::tick_attacks(api, world, now);
    fluid_processing::observe_requested(api, world, events);
    pattern_station::tick(api, world);
    portable_grid::tick(api, world, now, events);
    grid_search::catalogue::tick_placed(api, world, now);
    grid_search::deferred::tick(api, world, now);
    monitor_visual::tick(api, world, now, events);
    let has_monitor = now.is_multiple_of(10) && HAS_MONITOR_SESSIONS.load(Ordering::Acquire);
    if events.is_empty()
        && !matrix_menu::has_pending()
        && !has_monitor
        && !HAS_PORTS.load(Ordering::Acquire)
        && !energy::has_controllers()
    {
        return;
    }
    let Some(dim) = world.dimension_id() else {
        return;
    };
    if !events.is_empty() {
        if api.local_provider_ticks {
            provider_clock::observe(api, dim, events);
        }
        bridge::index(api, dim, events);
        constructor::observe_events(api, dim, events);
        export_status::observe_events(api, dim, events);
    }
    tick_work(api, world, dim, now, events);
    energy::tick(api, world, dim, now, events);
}

fn transfer_seed(now: u64, site: Pos) -> u64 {
    now ^ (site.x as u64).rotate_left(17) ^ (site.z as u64).rotate_left(39) ^ site.y as u64
}

fn save_export_schedule(world: World<'_>, site: Pos, before: usize, policy: &transfer::Port) {
    if before != policy.index {
        transfer::update(world, site, true, |current| {
            if current.scheduling != policy.scheduling || current.index != before {
                return false;
            }
            current.index = policy.index;
            true
        });
    }
}

fn work_receiver_port(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    (role, face): (Role, u8),
    policy: &mut transfer::Port,
    now: u64,
) {
    let Some(attached) = transfer::endpoint(site, face) else {
        return;
    };
    let insert = role == Role::Importer;
    let prior = policy.index;
    let mut results = [None; transfer::FILTER_SLOTS];
    let done = bridge::with_receiver_device(api, world, site, role, None, |source, net, link| {
        let targets = storage_policy::targets(api, source, net, insert)?;
        let nearby = link.receiver_targets(api)?;
        let fluids = mixed_fluid::LinkedBanks {
            world: source,
            network: net,
            digital: &targets,
            nearby: &nearby,
            local: [site, link.receiver_guard()],
            remote: link.source_guards(),
        };
        let link = bridge::MachineLink::Upstream {
            device: site,
            role,
            link,
        };
        let mut providers = targets
            .iter()
            .filter(|target| !target.is_interface())
            .map(|target| transfer::MachineProvider {
                provider: transfer::Provider::Digital(target),
                link: Some(link),
            })
            .chain(nearby.iter().map(|target| transfer::MachineProvider {
                provider: transfer::Provider::Digital(&target.target),
                link: None,
            }))
            .collect::<Vec<_>>();
        providers.sort_by_key(|source| source.provider.order(insert));
        let mut io = transfer::Live {
            containers: api.containers,
            transactions: api.transfers,
            world,
        };
        if insert {
            if mixed_import::import(api, &mut io, attached, &providers, policy).is_none() {
                fluids.import(api, world, attached, policy);
            }
        } else {
            // The adjacent inventory or vessel belongs to the receiver's
            // world; only the actual linked digital banks are remote.
            let policy_fuzzy = policy.fuzzy;
            mixed_export::export(
                api,
                &mut io,
                &providers,
                attached,
                policy,
                transfer_seed(now, site),
                |policy, filter| fluids.export(api, world, attached, policy, filter),
                |filter, amount| {
                    // The complete receiver-side transfer already checked its local
                    // banks. Request on the paid Controller, never at a same-position
                    // block here or via an unknown foreign provider.
                    if !transfer::has_unplanned_external(source, net)
                        && network_amount(api, source, net, filter, policy_fuzzy) == Some(0)
                    {
                        export_status::Status::from_request(request::ensure(
                            api,
                            source,
                            net.controller,
                            net,
                            filter,
                            amount,
                        ))
                    } else {
                        export_status::Status::Neutral
                    }
                },
                &mut results,
            );
        }
        Some(())
    });
    if !insert && done.is_some() {
        save_export_schedule(world, site, prior, policy);
        export_status::publish(api, world, site, results);
    }
}

fn tick_work(api: Runtime, world: World<'_>, dim: &str, now: u64, events: &[ContentEvent]) {
    matrix_menu::tick(api, world, dim);
    monitor::tick(api, world, dim, now);
    if events.is_empty() && !HAS_PORTS.load(Ordering::Acquire) {
        return;
    }
    let sites = {
        let Ok(mut index) = PORTS.lock() else { return };
        let current = if let Some(existing) = index.get_mut(dim) {
            existing
        } else if events.is_empty() {
            return;
        } else {
            index.entry(dim.to_string()).or_default()
        };
        for event in events {
            current.remove(&event.position);
            if event.reason != content::UNLOADED
                && event.reason != content::MOVED_STATE_CHANGED
                && blocks::node(api.content, event.state).is_some_and(|node| {
                    (!api.local_provider_ticks || node.role != Role::Autocrafter)
                        && matches!(
                            node.role,
                            Role::Importer
                                | Role::Exporter
                                | Role::Autocrafter
                                | Role::AutocrafterManager
                                | Role::Grid
                                | Role::CraftingGrid
                                | Role::PatternGrid
                                | Role::Relay
                                | Role::Destructor
                                | Role::Constructor
                                | Role::Detector
                                | Role::DiskInterface
                                | Role::Interface
                                | Role::NetworkTransmitter
                        )
                })
            {
                current.insert(event.position, now);
            }
        }
        let mut positions: Vec<_> = current.keys().copied().collect();
        if !events.is_empty() {
            HAS_PORTS.store(
                index.values().any(|positions| !positions.is_empty()),
                Ordering::Release,
            );
        }
        if positions.is_empty() {
            return;
        }
        positions.sort_by_key(|site| (site.x, site.y, site.z));
        let start = ((now as usize).wrapping_mul(64)) % positions.len();
        positions
            .iter()
            .cycle()
            .skip(start)
            .take(positions.len().min(64))
            .copied()
            .collect::<Vec<_>>()
    };
    let Ok(_guard) = OPERATIONS.try_lock() else {
        return;
    };
    let mut states = vec![content::UNLOADED_STATE; sites.len()];
    if !world.read(&sites, &mut states) {
        return;
    }
    let mut networks = Vec::<Network>::new();
    let mut outbound = HashMap::new();
    for (site, block_state) in sites.into_iter().zip(states) {
        if block_state == content::UNLOADED_STATE {
            continue;
        }
        let state = [block_state];
        let Some((definition, face)) = blocks::kind(api.content, state[0]) else {
            continue;
        };
        if !matches!(
            definition.role,
            Role::Importer
                | Role::Exporter
                | Role::Autocrafter
                | Role::AutocrafterManager
                | Role::Grid
                | Role::CraftingGrid
                | Role::PatternGrid
                | Role::Relay
                | Role::Destructor
                | Role::Detector
                | Role::DiskInterface
                | Role::Interface
                | Role::Constructor
                | Role::NetworkTransmitter
        ) {
            continue;
        }
        if definition.role == Role::Relay {
            relay::refresh_active(api, world, site, state[0], definition.id);
            continue;
        }
        if definition.role == Role::AutocrafterManager {
            manager::refresh_active(api, world, site, state[0]);
            continue;
        }
        if definition.role == Role::Interface {
            interface::tick(api, world, site, state[0]);
            continue;
        }
        let disk_interface = if definition.role == Role::DiskInterface {
            let Some(config) = settings::load::<disk_interface::Interface>(world, site) else {
                continue;
            };
            if !config.policy.enabled(world.has_neighbor_signal(site)) {
                continue;
            }
            Some(config)
        } else {
            None
        };
        let constructor = if definition.role == Role::Constructor {
            let Some(config) = settings::load::<constructor::Constructor>(world, site) else {
                continue;
            };
            if !config.redstone.active(world.has_neighbor_signal(site)) {
                continue;
            }
            Some(config)
        } else {
            None
        };
        let breaker = if definition.role == Role::Destructor {
            let Some(config) = destructor::load(world, site) else {
                continue;
            };
            if !config.redstone.active(world.has_neighbor_signal(site)) {
                continue;
            }
            Some(config)
        } else {
            None
        };
        let policy = if matches!(
            definition.role,
            Role::Grid
                | Role::CraftingGrid
                | Role::PatternGrid
                | Role::Autocrafter
                | Role::Destructor
                | Role::Detector
                | Role::DiskInterface
                | Role::Constructor
                | Role::NetworkTransmitter
        ) {
            None
        } else {
            let Some(policy) = transfer::load(world, site, definition.role == Role::Exporter)
            else {
                continue;
            };
            if !policy.enabled(world.has_neighbor_signal(site)) {
                continue;
            }
            Some(policy)
        };
        let due = {
            let Ok(mut current) = PORTS.lock() else {
                continue;
            };
            let Some(next) = current
                .get_mut(dim)
                .and_then(|positions| positions.get_mut(&site))
            else {
                continue;
            };
            if now < *next {
                false
            } else {
                *next = now.saturating_add(match &breaker {
                    Some(config) => config.work_tick_rate(),
                    None if matches!(definition.role, Role::Autocrafter | Role::Detector) => 1,
                    None if blocks::oriented_grid(definition.role) => 10,
                    None if definition.role == Role::NetworkTransmitter => 20,
                    None => constructor.as_ref().map_or_else(
                        || {
                            disk_interface
                                .as_ref()
                                .map(|config| &config.policy)
                                .or(policy.as_ref())
                                .map_or(9, transfer::Port::work_tick_rate)
                        },
                        constructor::Constructor::work_tick_rate,
                    ),
                });
                true
            }
        };
        if !due {
            continue;
        }
        if blocks::oriented_grid(definition.role) {
            // Use the same paid/reachable network authority as opening the Grid. Reuse the
            // budgeted result for neighboring Grids/Detectors in this existing bounded cohort.
            let active = networks.iter().any(|net| net.nodes.contains_key(&site))
                || match graph(api, world, site) {
                    Ok(net) => {
                        networks.push(net);
                        true
                    }
                    Err(network::Error::MissingController)
                        if matches!(definition.role, Role::Grid | Role::CraftingGrid) =>
                    {
                        bridge::with_wired_grid(api, world, site, None, |_, _, _| Some(()))
                            .is_some()
                            || (definition.role == Role::Grid
                                && bridge::relayed::resolve(api, world, site, None).is_some())
                    }
                    Err(_) => false,
                };
            if let Some(next) =
                blocks::grid_display_state(api.content, &definition, state[0], active, false)
                && next != state[0]
            {
                world.compare_state(site, state[0], next);
            }
            continue;
        }
        if definition.role == Role::NetworkTransmitter {
            bridge::refresh(api, world, site, state[0], definition.id);
            continue;
        }
        if definition.role == Role::DiskInterface {
            if let Ok(net) = graph(api, world, site) {
                disk_interface::work(api, world, site, &net);
            }
            continue;
        }
        if definition.role == Role::Detector {
            let index = match networks
                .iter()
                .position(|net| net.nodes.contains_key(&site))
            {
                Some(index) => Some(index),
                None => graph(api, world, site).ok().map(|net| {
                    networks.push(net);
                    networks.len() - 1
                }),
            };
            let root = index.and_then(|index| {
                let net = &networks[index];
                let linked = outbound
                    .entry(net.controller)
                    .or_insert_with(|| bridge::outbound_targets(api, world, net));
                Some((net, linked.as_deref()?))
            });
            refresh_detector(api, world, site, state[0], root);
            continue;
        }
        let index = if let Some(index) = networks
            .iter()
            .position(|net| net.nodes.contains_key(&site))
        {
            index
        } else {
            let net = match graph(api, world, site) {
                Ok(net) => net,
                Err(network::Error::MissingController)
                    if matches!(definition.role, Role::Importer | Role::Exporter) =>
                {
                    if let Some(mut policy) = policy {
                        work_receiver_port(
                            api,
                            world,
                            site,
                            (definition.role, face),
                            &mut policy,
                            now,
                        );
                    }
                    continue;
                }
                Err(network::Error::MissingController) if definition.role == Role::Destructor => {
                    if let Some(config) = &breaker {
                        destructor::work_receiver(api, world, site, face, config);
                        networks.clear();
                        outbound.clear();
                    }
                    continue;
                }
                Err(network::Error::MissingController) if definition.role == Role::Constructor => {
                    if let Some(config) = constructor {
                        constructor::work_linked(api, world, site, face, config, now);
                    }
                    continue;
                }
                Err(_) => continue,
            };
            networks.push(net);
            networks.len() - 1
        };
        let net = &networks[index];
        if definition.role == Role::Autocrafter {
            if let Some(state) = autocrafting::load(world, site) {
                run_autocrafter(api, world, site, net, state);
            }
            continue;
        }
        if let Some(config) = constructor {
            constructor::work(api, world, site, face, net, config, now);
            continue;
        }
        if let Some(config) = &breaker {
            destructor::work(api, world, site, face, net, config);
            // The broken block may have been part of a cached network.
            networks.clear();
            outbound.clear();
            continue;
        }
        let Some(mut policy) = policy else {
            continue;
        };
        let Some(attached) = transfer::endpoint(site, face) else {
            continue;
        };
        let external =
            transfer::external_connections(world, net, definition.role == Role::Importer);
        let Some(digital) =
            storage_policy::targets(api, world, net, definition.role == Role::Importer)
        else {
            continue;
        };
        let distant = outbound
            .entry(net.controller)
            .or_insert_with(|| bridge::outbound_targets(api, world, net));
        let linked = distant.as_deref().unwrap_or_default();
        let mut io = transfer::Live {
            containers: api.containers,
            transactions: api.transfers,
            world,
        };
        if definition.role == Role::Importer {
            // Fluid-only allowlists and extraction-only contacts cannot receive
            // an item. They remain available to the separate fluid route.
            let external: Vec<_> = external
                .into_iter()
                .filter(|(_, policy)| {
                    policy.can_insert
                        && (!policy.allowlist || policy.filters.iter().any(Option::is_some))
                })
                .collect();
            let waiting = waiting_tasks(world, net);
            let claimed = waiting.as_ref().and_then(|tasks| {
                mixed_import::typed_child_output(api, &mut io, attached, &policy, net, tasks)
                    .or_else(|| {
                        if !external.is_empty() || !linked.is_empty() {
                            return None;
                        }
                        let targets =
                            transfer::machine_providers(&external, &digital, linked, true);
                        mixed_import::guarded_root_output(
                            api, &mut io, attached, &policy, net, &targets, tasks,
                        )
                    })
            });
            let moved = match (claimed, waiting) {
                (Some(settled), _) => settled,
                (None, None) if digital.is_empty() && linked.is_empty() => {
                    transfer::route_configured(&mut io, attached, &external, &policy, None) > 0
                }
                (None, None) => {
                    let targets = transfer::machine_providers(&external, &digital, linked, true);
                    mixed_import::import(api, &mut io, attached, &targets, &policy).is_some()
                }
                (None, Some(mut waiting)) if external.is_empty() => {
                    let targets = transfer::machine_providers(&external, &digital, linked, true);
                    if let Some((item, local)) =
                        mixed_import::import(api, &mut io, attached, &targets, &policy)
                    {
                        if local > 0 {
                            waiting.notify(
                                &autocrafting::Resource::Item(item),
                                u64::from(local),
                                |task, item, left| task.after_insert(item, left),
                            );
                            waiting.save(world);
                        }
                        true
                    } else {
                        false
                    }
                }
                (None, Some(mut waiting)) => {
                    let mut io = Intercepting {
                        live: io,
                        api,
                        waiting: &mut waiting,
                    };
                    let moved =
                        transfer::route_configured(&mut io, attached, &external, &policy, None);
                    waiting.save(world);
                    moved > 0
                }
            };
            if !moved {
                mixed_fluid::import(api, world, net, attached, &digital, &policy);
            }
        } else {
            let index = policy.index;
            let seed = transfer_seed(now, site);
            let fuzzy = policy.fuzzy;
            use export_status::Status;
            let mut results = [None; transfer::FILTER_SLOTS];
            let missing = |filter: &Stack, amount| {
                if distant.is_some() && network_amount(api, world, net, filter, fuzzy) == Some(0) {
                    Status::from_request(request::ensure(api, world, site, net, filter, amount))
                } else {
                    Status::Neutral
                }
            };
            if digital.is_empty() && linked.is_empty() {
                transfer::export_with_missing(
                    &mut io,
                    &external,
                    attached,
                    &mut policy,
                    seed,
                    missing,
                    &mut results,
                );
            } else {
                let sources = transfer::machine_providers(&external, &digital, linked, false);
                mixed_export::export(
                    api,
                    &mut io,
                    &sources,
                    attached,
                    &mut policy,
                    seed,
                    |policy, filter| {
                        mixed_fluid::export(
                            api,
                            world,
                            attached,
                            &digital,
                            policy,
                            filter,
                            |key, amount, autocraft, refused| {
                                let absent = distant.is_some()
                                    && !transfer::has_unplanned_external(world, net)
                                    && digital.iter().all(|cell| {
                                        mixed_fluid::fluid_absent(world, cell, key, policy.fuzzy)
                                    })
                                    && linked.iter().all(|cell| {
                                        cell.link.observe(|remote| {
                                            mixed_fluid::fluid_absent(
                                                remote,
                                                &cell.target,
                                                key,
                                                policy.fuzzy,
                                            )
                                        }) == Some(true)
                                    });
                                if absent {
                                    return Some(if autocraft {
                                        Status::from_request(request::ensure_resource(
                                            api,
                                            world,
                                            site,
                                            net,
                                            &autocrafting::Resource::Fluid(key.clone()),
                                            amount,
                                        ))
                                    } else {
                                        Status::Missing
                                    });
                                }
                                let present = digital.iter().any(|cell| {
                                    mixed_fluid::fluid_present(world, cell, key, policy.fuzzy)
                                }) || linked.iter().any(|cell| {
                                    cell.link.observe(|remote| {
                                        mixed_fluid::fluid_present(
                                            remote,
                                            &cell.target,
                                            key,
                                            policy.fuzzy,
                                        )
                                    }) == Some(true)
                                });
                                (present && refused).then_some(Status::Refused)
                            },
                        )
                    },
                    missing,
                    &mut results,
                );
            }
            save_export_schedule(world, site, index, &policy);
            export_status::publish(api, world, site, results);
        }
    }
}

moddedmc_api::export_mod!(RefinedStorage);
