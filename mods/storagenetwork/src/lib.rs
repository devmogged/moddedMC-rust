//! Native Simple Storage Network 1.13.2. The graph is resolved against the live loaded world;
//! a network requires exactly one root and explicit link cables before any container is exposed.
//! The network catalogue and crafting matrix share the loaded storage behind the cable graph.

mod blocks;
mod builder;
mod cable;
mod chunkload;
mod collector;
mod comparator;
mod cradle;
mod craft;
mod drawer;
mod drawer_carry;
mod drawer_front;
mod exchange;
mod filter;
mod filter_panel;
mod holder_menu;
mod inventory;
mod network_guide;
mod panel;
mod picker;
mod preferences;
mod process;
mod receiver;
mod release_layouts;
mod remote;
mod scheduler;
mod search;
mod settings;
mod stack;
mod topology;

use inventory::{Live, RequestAmount};
use moddedmc_api::{
    InterfaceUnavailable, Mod, Player, Pos, RegistrationError, Registry,
    containers::{self, Containers, MixedItemTransfer, Transfers},
    content::{self, Content, ContentEvent, World, WorldExtension},
    crafting::{self, Crafting},
    entities::{self, EntitiesExtension},
    interaction::{
        self, BlockUseResult, Interaction, InteractionExtension, UseBlock, UseItem, UseResult,
    },
    inventory_menu::{
        self, Access, Action, ActionSlots, Actions, Catalogue, Control, Cursor, GhostClick,
        GhostClickKind, GhostSlots, MenuKind, Validity,
    },
    item_input::{self, ItemInput, Offer},
    items::{self, Item, ItemDefaults, Items},
    stacks::{self, ItemStacks},
    tags::{self, Tags},
    text_localization::{self, StackText},
};
use preferences::{Listing, Owner, Setting};
use std::collections::HashMap;
use std::sync::{
    Arc, LazyLock, Mutex, OnceLock,
    atomic::{AtomicU64, Ordering},
};
use topology::{Endpoint, Network, Role, neighbor};

const VISIBLE: usize = 45;
const MENU_SLOTS: usize = 54;
const PREVIOUS: u64 = 1000;
const NEXT: u64 = 1001;
const SORT_NEXT: u64 = 1002;
const SORT_DOWN: u64 = 1003;
const FILTER_TOGGLE: u64 = 2000;
const FILTER_CLEAR: u64 = 2001;
const FILTER_MATCH_COMPONENTS: u64 = 2002;
const FILTER_REDSTONE: u64 = 2003;
const OP_COMPARE: u64 = 2004;
const OP_INCREASE: u64 = 2005;
const OP_DECREASE: u64 = 2006;
const OP_INCREASE_STACK: u64 = 2007;
const OP_SAMPLE: u64 = 2008;
const PRIORITY_INCREASE: u64 = 2009;
const PRIORITY_DECREASE: u64 = 2010;
const PROCESS_ALWAYS: u64 = 2011;
const PROCESS_QUEUE: u64 = 2012;
const PROCESS_CLEAR_INPUT: u64 = 2013;
const PROCESS_CLEAR_OUTPUT: u64 = 2014;
const PROCESS_INPUT_FACE: u64 = 2015;
const PROCESS_OUTPUT_FACE: u64 = 2016;
const FILTER_SAMPLE: u64 = 2100;
const UPGRADE_SLOT: u64 = 2200;
const UPGRADE_INSERT: u64 = UPGRADE_SLOT + release_layouts::CABLE_UPGRADE_SLOTS as u64;
const PROCESS_CRAFT_MODE: u64 = 2017;
const PROCESS_CRAFT_SKIP: u64 = 2018;
const PROCESS_CRAFT_RESET: u64 = 2019;
/// Java `SET_COUNT` minus button and `IMPORT_FILTERS` button of the processing screen.
const PROCESS_DEQUEUE: u64 = 2020;
const PROCESS_IMPORT: u64 = 2021;
const PROCESS_RESET: u64 = 2022;
const FILTER_IMPORT: u64 = 2023;
const PROCESS_CRAFT_CELL: u64 = 2400;
const CRAFTER_CELLS: [usize; 9] = [0, 1, 2, 9, 10, 11, 18, 19, 20];
const CRAFTER_PREVIEW: usize = 13;
/// Java `ScreenCableProcess.handleGridClick`: an empty ingredient or output ghost slot
/// takes a one-count copy of the carried stack (`SAVE_FILTER_IN` / `SAVE_FILTER_OUT`).
const PROCESS_INPUT_SET: u64 = 2500;
const PROCESS_OUTPUT_SET: u64 = PROCESS_INPUT_SET + PROCESS_GHOSTS as u64;
const PROCESS_GHOSTS: usize = 9;
const PROCESS_OUTPUT_SLOT: usize = 31;
const DRAWER_EXTRACT_ONE: u64 = 3000;
const DRAWER_EXTRACT_STACK: u64 = 3001;
const DRAWER_CLEAR_LOCK: u64 = 3002;
const SESSION_TTL: u64 = 20 * 60 * 5;

#[derive(Clone, Copy)]
pub(crate) struct Runtime {
    pub content: Content,
    containers: Containers,
    transfers: Transfers,
    mixed: MixedItemTransfer,
    crafting: Crafting,
    stacks: ItemStacks,
    tags: Tags,
    text: StackText,
    menus: Actions,
    catalogue: Catalogue,
    cursor: Cursor,
    linked: containers::LinkedInventoryTransfer,
    machines: containers::LinkedItemTransfer,
    remote_items: containers::LinkedItemActions,
    kind: MenuKind,
    chunkload: chunkload::Registered,
}
pub(crate) static RUNTIME: OnceLock<Runtime> = OnceLock::new();
// All mods receive stock menu callbacks today; reserve a mod-specific session
// namespace so an unrelated menu cannot collide with a stale Storage Network
// inventory ID that happens to have the same owner.
static NEXT_SESSION: AtomicU64 = AtomicU64::new(0x5353_0000_0000_0001);
static SESSIONS: LazyLock<Mutex<HashMap<u64, Session>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
/// Dimension -> loaded cable position -> next eligible game tick. A missed processing window
/// remains due until visited, including when the 128-cable budget rotates across a big network.
static SITES: LazyLock<Mutex<HashMap<String, HashMap<Pos, scheduler::Cable>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static HAS_SITES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static OPERATIONS: Mutex<()> = Mutex::new(());

#[derive(Clone)]
struct Session {
    site: Pos,
    dimension: String,
    owner: String,
    page: search::Page,
    visible: Arc<[stack::Request]>,
    created: u64,
    remote: Option<remote::Remote>,
    incarnation: u64,
    block_state: u32,
    filter_id: Option<&'static str>,
    filter_snapshot: Option<Vec<u8>>,
}

/// The root and cable network use the source block identifiers so preexisting item identities
/// and datapack recipe keys match the Java mod.
struct StorageNetwork;
impl Mod for StorageNetwork {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let content = content::require()?;
        content.require_extension(WorldExtension::Dimension)?;
        content.require_extension(WorldExtension::ContentEntityTransaction)?;
        content.require_extension(WorldExtension::NeighborSignal)?;
        content.require_extension(WorldExtension::DescribeState)?;
        content.require_extension(WorldExtension::FluidId)?;
        content.require_neighbor_shape()?;
        content.require_block_material()?;
        content.require_dynamic_comparator_output()?;
        let interaction = interaction::require()?;
        interaction.require_extension(InteractionExtension::BlockUse)?;
        interaction.require_extension(InteractionExtension::BlockItemPlaced)?;
        interaction.require_extension(InteractionExtension::ImmediateItemUse)?;
        picker::require(content, interaction)?;
        content.require_extension(WorldExtension::GameTime)?;
        interaction.require_extension(InteractionExtension::BlockAttackStart)?;
        entities::require()?.require_extension(EntitiesExtension::Player)?;
        exchange::require(item_input::require()?)?;
        craft::require()?;
        panel::start();
        cradle::require()?;
        drawer_front::require()?;
        settings::load();
        containers::require_guarded_item_debit()?;
        moddedmc_api::block_output::require()?.require_multi_cell_break()?;
        // The rest of the runtime is installed after the host freezes the registered menu kind.
        let _ = EARLY.set(Early {
            content,
            interaction,
            containers: containers::require()?,
            transfers: containers::require_transfers()?,
            mixed: containers::require_crafter_mixed_item_transfer()?,
            crafting: crafting::require()?,
            stacks: stacks::require()?,
            tags: tags::require()?,
            text: text_localization::require_stack_text()?,
            menus: inventory_menu::require_actions()?,
            catalogue: inventory_menu::require_catalogue()?,
            cursor: inventory_menu::require_cursor()?,
            linked: containers::require_linked_inventory_transfer()?,
            machines: containers::require_linked_item_transfer()?,
            remote_items: containers::require_linked_item_actions()?,
            items: items::require()?,
            item_defaults: items::require_defaults()?,
            input: item_input::require()?,
            collector: collector::Hooks::require()?,
            chunkload: chunkload::Hooks::require()?,
        });
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let early = *EARLY.get().ok_or(RegistrationError::InvalidDefinition)?;
        blocks::register(early.content, registry)?;
        cable::register_breaks(registry)?;
        early.content.on_comparator_output(
            registry,
            &["storagenetwork:master"],
            comparator::query,
        )?;
        early.input.register(
            registry,
            &[
                "storagenetwork:request",
                "storagenetwork:request_expanded",
                "storagenetwork:inventory",
                "storagenetwork:master",
                "storagenetwork:collector",
                exchange::ID,
            ],
            receive_hopper,
        )?;
        exchange::register(early.input, registry)?;
        for (id, label, carrier) in [
            (
                "storagenetwork:inventory_remote",
                "Storage Remote",
                "minecraft:compass",
            ),
            (
                "storagenetwork:crafting_remote",
                "Crafting Remote",
                "minecraft:compass",
            ),
            (
                "storagenetwork:expanded_remote",
                "Expanded Remote",
                "minecraft:compass",
            ),
            (
                "storagenetwork:collector_remote",
                "Collector Remote",
                "minecraft:compass",
            ),
            (
                "storagenetwork:picker_remote",
                "Picker Remote",
                "minecraft:compass",
            ),
            (
                "storagenetwork:builder_remote",
                "Builder Remote",
                "minecraft:compass",
            ),
            (
                "storagenetwork:speed_upgrade",
                "Speed Upgrade",
                "minecraft:repeater",
            ),
            (
                "storagenetwork:stack_upgrade",
                "Stack Upgrade",
                "minecraft:repeater",
            ),
            (
                "storagenetwork:operation_upgrade",
                "Operation Upgrade",
                "minecraft:repeater",
            ),
            (
                "storagenetwork:stock_upgrade",
                "Stock Upgrade",
                "minecraft:repeater",
            ),
            (
                "storagenetwork:single_upgrade",
                "Single Item Upgrade",
                "minecraft:repeater",
            ),
            (
                "storagenetwork:slow_upgrade",
                "Slow Upgrade",
                "minecraft:repeater",
            ),
            (
                "storagenetwork:void_upgrade",
                "Void Upgrade",
                "minecraft:repeater",
            ),
            (
                "storagenetwork:chunkload_upgrade",
                "Chunkload Upgrade",
                "minecraft:repeater",
            ),
        ] {
            let model = format!(
                "storagenetwork:item/{}",
                id.strip_prefix("storagenetwork:").unwrap()
            );
            let item = Item {
                id,
                display_name: label,
                carrier,
                model: &model,
            };
            if is_remote_item(id) {
                early
                    .item_defaults
                    .add_item(registry, &item, &remote_defaults()?)?;
            } else {
                early.items.add_item(registry, &item)?;
            }
        }
        early.items.add_item(
            registry,
            &Item {
                id: network_guide::ITEM,
                display_name: "Network Guide Book",
                carrier: "minecraft:book",
                model: "minecraft:item/book",
            },
        )?;
        let kind = early.menus.menus().register(registry, |_change| {})?;
        early.menus.on_action(registry, action)?;
        craft::register(registry)?;
        early.catalogue.bind(catalogue_valid, catalogue_click)?;
        early.interaction.on_use_block(registry, used)?;
        early.interaction.on_block_item_placed(registry, |event| {
            receiver::placed(event);
            drawer_carry::placed(event);
        })?;
        early.interaction.on_use_item(registry, |ctx| {
            if ctx.item == network_guide::ITEM {
                network_guide::use_item(ctx)
            } else {
                use_remote(ctx)
            }
        })?;
        early.interaction.on_pre_use_ray(registry, |ctx| {
            picker::use_remote(ctx) || builder::use_remote(ctx)
        })?;
        early
            .interaction
            .on_block_attack_start(registry, |ctx| builder::select(ctx) || drawer::attack(ctx))?;
        early.collector.register(registry)?;
        let chunkload = early.chunkload.register(registry)?;
        early.content.on_tick(registry, tick)?;
        early
            .content
            .on_neighbor_shape(registry, cable::neighbor_shape)?;
        registry.add_command("storagenetwork", "Give a Storage Network Root", 0)?;
        RUNTIME
            .set(Runtime {
                content: early.content,
                containers: early.containers,
                transfers: early.transfers,
                mixed: early.mixed,
                crafting: early.crafting,
                stacks: early.stacks,
                tags: early.tags,
                text: early.text,
                menus: early.menus,
                catalogue: early.catalogue,
                cursor: early.cursor,
                linked: early.linked,
                machines: early.machines,
                remote_items: early.remote_items,
                kind,
                chunkload,
            })
            .map_err(|_| RegistrationError::DuplicateId)?;
        Ok(())
    }

    fn menu_click(&self, player: Player<'_>, action: &str) {
        network_guide::click(&player, action);
    }

    fn command(&self, _tag: u64, command: moddedmc_api::Command<'_>) -> i32 {
        command
            .player
            .map_or(0, |p| i32::from(p.give_block("storagenetwork:master")))
    }
}

#[derive(Clone, Copy)]
struct Early {
    content: Content,
    interaction: Interaction,
    containers: Containers,
    transfers: Transfers,
    mixed: MixedItemTransfer,
    crafting: Crafting,
    stacks: ItemStacks,
    tags: Tags,
    text: StackText,
    menus: Actions,
    catalogue: Catalogue,
    cursor: Cursor,
    linked: containers::LinkedInventoryTransfer,
    machines: containers::LinkedItemTransfer,
    remote_items: containers::LinkedItemActions,
    items: Items,
    item_defaults: ItemDefaults,
    input: ItemInput,
    collector: collector::Hooks,
    chunkload: chunkload::Hooks,
}
static EARLY: OnceLock<Early> = OnceLock::new();

/// Both halves of one vanilla double chest expose its entire 54-slot inventory.
/// Canonicalizing the target means linked inventory counts stay exact and an
/// import/export cable cannot attempt to transfer between the two views of
/// that same physical chest. Non-chest containers keep their actual position.
fn inventory_identity(content: Content, world: World<'_>, target: Pos) -> Pos {
    let mut state = [content::UNLOADED_STATE];
    if !world.read(&[target], &mut state) || state[0] == content::UNLOADED_STATE {
        return target;
    }
    topology::canonical_chest_state(content, target, state[0], |other| {
        let mut neighbor = [content::UNLOADED_STATE];
        (world.read(&[other], &mut neighbor) && neighbor[0] != content::UNLOADED_STATE)
            .then_some(neighbor[0])
    })
}

fn graph(api: Runtime, world: World<'_>, origin: Pos) -> Result<Network, topology::Error> {
    receiver::graph(api, world, origin)
}

/// Resolve a bound remote at its master, even when the player and storage
/// are in two different dimensions. Never interpret the same coordinates locally.
fn with_remote<R>(
    api: Runtime,
    dimension: &str,
    root: Pos,
    visit: impl FnOnce(World<'_>, &Network) -> Option<R>,
) -> Option<R> {
    content::loaded_worlds::require()
        .ok()?
        .with_world(dimension, |master| {
            if !is_entry_point(api, master, root, true) {
                return None;
            }
            let net = graph(api, master, root).ok()?;
            visit(master, &net)
        })?
}

fn connect(api: Runtime, world: World<'_>, net: &mut topology::Segment) {
    // The cable connection state owns the selected inventory direction.
    // A missing/unloaded selected inventory must not silently reroute
    // operations to another face. Neighbor/load events refresh that state.
    let mut positions: Vec<_> = net.nodes.keys().copied().collect();
    positions.sort_by_key(|pos| (pos.x, pos.y, pos.z));
    let mut identities = HashMap::new();
    for cable in positions {
        let node = net.nodes[&cable];
        if node.role == Role::Cradle {
            net.endpoints.push(Endpoint {
                cable,
                target: cable,
                face: node.face,
                role: Role::Link,
            });
            continue;
        }
        if !node.role.endpoint() {
            continue;
        }
        let mut state = [content::UNLOADED_STATE];
        let Some(filter) = world
            .read(&[cable], &mut state)
            .then(|| blocks::kind(api.content, state[0]))
            .flatten()
            .and_then(|(def, _)| filter::load(world, cable, def.id))
        else {
            net.missing_link |= node.role == Role::Link;
            continue;
        };
        // An unpowered redstone-controlled storage link is absent from the available
        // storage views, but remains a member of the physical cable topology.
        if node.role == Role::Link && !filter.enabled(world.has_neighbor_signal(cable)) {
            continue;
        }
        let process_faces = (filter.process.input_face, filter.process.output_face);
        net.filters.insert(cable, filter);
        let face = node.face;
        let Some(target) = topology::neighbor(cable, face) else {
            continue;
        };
        if net.nodes.contains_key(&target) {
            continue;
        }
        let attached = if node.role == Role::Process {
            // Process cable accesses its machine via configurable input and
            // output faces, which may differ from the physical attachment side.
            api.containers.at(world, target, process_faces.0).is_some()
                || api.containers.at(world, target, process_faces.1).is_some()
        } else {
            api.containers.at(world, target, face ^ 1).is_some()
        };
        if attached {
            let mut target_state = [content::UNLOADED_STATE];
            if world.read(&[target], &mut target_state)
                && target_state[0] != content::UNLOADED_STATE
                && !settings::allows_target(api.content, target_state[0])
            {
                continue;
            }
            let target = *identities
                .entry(target)
                .or_insert_with(|| inventory_identity(api.content, world, target));
            net.endpoints.push(Endpoint {
                cable,
                target,
                face: face ^ 1,
                role: node.role,
            });
        } else if node.role == Role::Link {
            net.missing_link = true;
        }
    }
    net.order_endpoints();
}

fn within_reach(player: &Player<'_>, dimension: &str, site: Pos) -> bool {
    if player.dimension() != dimension {
        return false;
    }
    let p = player.position();
    let sq = (p.x - f64::from(site.x) - 0.5).powi(2)
        + (p.y - f64::from(site.y) - 0.5).powi(2)
        + (p.z - f64::from(site.z) - 0.5).powi(2);
    sq.is_finite() && sq <= 64.0
}

/// The menu stays in the world where the player opened it. A physical
/// terminal also requires reach. Remote actions check the bound master separately.
fn accessible(player: &Player<'_>, dimension: &str, site: Pos, remote: bool) -> bool {
    player.dimension() == dimension && (remote || within_reach(player, dimension, site))
}

fn live(api: Runtime, world: World<'_>) -> Live<'_> {
    Live {
        api: api.containers,
        transfers: api.transfers,
        mixed: api.mixed,
        machines: api.machines,
        world,
    }
}

fn max_stack(api: Runtime, item: &stack::Stack) -> u32 {
    api.stacks
        .info(&item.raw)
        .map_or(64, |info| info.max_count.max(1))
}

fn show_catalogue(
    player: &Player<'_>,
    world: World<'_>,
    site: Pos,
    mut page: search::Page,
    remote: Option<remote::Remote>,
    expected: Option<(u64, u32)>,
    refresh: Option<u64>,
) -> bool {
    let Some(api) = RUNTIME.get().copied() else {
        return false;
    };
    let Some(dimension) = world.dimension_id() else {
        return false;
    };
    if !accessible(player, dimension, site, remote.is_some()) {
        return false;
    }
    let Some((net, (incarnation, block_state))) =
        remote::network(api, world, site, remote.as_ref(), expected)
    else {
        return false;
    };
    let sorting = remote.as_ref().map_or_else(
        || Listing::block(world, site, Owner::Inventory),
        |item| item.listing,
    );
    if refresh.is_none() {
        page.shape = panel::Shape::Large.enabled(player);
    }
    let Some((visible, pages)) = page.load(api, world, &net, sorting, VISIBLE) else {
        return false;
    };
    let mut slots = vec![None; MENU_SLOTS];
    let Some((managed, kind)) = craft::managed() else {
        return false;
    };
    let controls: Vec<_> = (0..VISIBLE)
        .chain([45, 49, 50, craft::FOCUS_SLOT, craft::SYNC_SLOT, 53])
        .map(|slot| Control {
            slot: slot as u8,
            tag: slot as u64,
        })
        .collect();
    for (i, request) in visible.iter().take(VISIBLE).enumerate() {
        let max = max_stack(api, &request.sample);
        let count = request.total.min(u64::from(max)).min(64) as u32;
        slots[i] = request.sample.with_count(count);
    }
    if page.index > 0 {
        slots[45] = indicator("minecraft:arrow");
    }
    if page.index + 1 < pages {
        slots[53] = indicator("minecraft:arrow");
    }
    sorting.controls(&mut slots, true);
    let session = Session {
        site,
        dimension: dimension.into(),
        owner: player.name().into(),
        page: page.clone(),
        visible: Arc::clone(&visible),
        created: moddedmc_api::tick_count(),
        remote: remote.clone(),
        incarnation,
        block_state,
        filter_id: None,
        filter_snapshot: None,
    };
    let access = [Access {
        take: false,
        insert: false,
    }; MENU_SLOTS];
    let present = |id| {
        if let Some(shape) = page.shape
            && !shape.show(player, kind, id, &visible)
        {
            let fallback = search::Page {
                query: page.query.clone(),
                ..Default::default()
            };
            return show_catalogue(
                player,
                world,
                site,
                fallback,
                remote,
                Some((incarnation, block_state)),
                Some(id),
            );
        }
        true
    };
    if let Some(id) = refresh {
        // Reopening a managed screen returns the cursor stack to the player.
        // Keep the current view after withdrawals and partial deposits.
        if managed.mutate(world, kind, id, &access, &slots, || true)
            && let Ok(mut sessions) = SESSIONS.lock()
            && let Some(current) = sessions.get_mut(&id)
        {
            *current = session;
            drop(sessions);
            return present(id);
        }
        return false;
    }
    let session_id = NEXT_SESSION.fetch_add(1, Ordering::Relaxed);
    let Ok(mut sessions) = SESSIONS.lock() else {
        return false;
    };
    let time = moddedmc_api::tick_count();
    sessions
        .retain(|_, s| s.owner != session.owner && time.saturating_sub(s.created) < SESSION_TTL);
    if sessions.len() > 512 {
        sessions.clear();
    }
    sessions.insert(session_id, session);
    drop(sessions);
    let opened = managed.open(
        player,
        kind,
        session_id,
        &format!(
            "Storage Network {}{} {}/{}",
            sorting.mode.label(),
            if sorting.descending { "↓" } else { "↑" },
            page.index + 1,
            pages
        ),
        inventory_menu::ManagedSlots {
            world,
            access: &access,
            controls: &controls,
            context: &[],
        },
        || Some(slots),
    ) && inventory_menu::require_managed_catalogue().is_ok_and(|catalogue| {
        let samples = controls
            .iter()
            .fold(0, |mask, control| mask | (1 << control.slot));
        catalogue.allow(player, kind, session_id, samples, 0, true)
    });
    if opened {
        search::attach(player, kind, session_id, &page.query);
        return present(session_id);
    } else if let Ok(mut sessions) = SESSIONS.lock() {
        sessions.remove(&session_id);
    }
    opened
}

fn has_filter_import(block: &str) -> bool {
    matches!(
        block,
        "storagenetwork:filter_kabel"
            | "storagenetwork:import_filter_kabel"
            | "storagenetwork:export_kabel"
    )
}

/// Both cable screens edit ghost samples. Normal filters copy the whole stack,
/// while the processing grid starts at one and adjusts the count separately.
fn show_filter(
    player: &Player<'_>,
    world: World<'_>,
    site: Pos,
    block: &'static str,
    refresh: Option<u64>,
) -> bool {
    let Some(api) = RUNTIME.get().copied() else {
        return false;
    };
    let Some(dimension) = world.dimension_id() else {
        return false;
    };
    if !within_reach(player, dimension, site) || !is_current_block(api, world, site, block) {
        return false;
    }
    let Some((policy, snapshot)) = filter::load_snapshot(world, site, block) else {
        return false;
    };
    let mut slots = vec![None; MENU_SLOTS];
    let mut controls = Vec::new();
    let crafting_mode =
        block == "storagenetwork:process_kabel" && !policy.process.crafting_grid.is_empty();
    if crafting_mode {
        for (i, (&slot, cell)) in CRAFTER_CELLS
            .iter()
            .zip(&policy.process.crafting_grid)
            .enumerate()
        {
            if let Some(pattern) = cell {
                slots[slot] = pattern.with_count(1);
            }
            controls.push(Control {
                slot: slot as u8,
                tag: PROCESS_CRAFT_CELL + i as u64,
            });
        }
        if let Some(grid) = process::recipe_grid(&policy.process.crafting_grid)
            && let Some(recipe) = api.crafting.match_recipe(world, 3, 3, &grid)
        {
            slots[CRAFTER_PREVIEW] = stack::Stack::parse(&recipe.result)
                .and_then(|result| result.with_count(result.count));
        }
    } else if block != "storagenetwork:process_kabel" {
        for (i, slot) in slots.iter_mut().take(filter::MAX_FILTERS).enumerate() {
            if let Some(index) = policy.filter_slots.index(policy.patterns.len(), i) {
                *slot = Some(policy.patterns[index].raw.clone());
            }
            controls.push(Control {
                slot: i as u8,
                tag: FILTER_SAMPLE + i as u64,
            });
        }
    }
    if filter_panel::has_rack(block) {
        let start = if crafting_mode {
            PROCESS_OUTPUT_SLOT
        } else {
            18
        };
        for i in 0..release_layouts::CABLE_UPGRADE_SLOTS {
            slots[start + i] = policy.upgrade(i).map(|stack| stack.raw.clone());
            controls.push(Control {
                slot: (start + i) as u8,
                tag: UPGRADE_SLOT + i as u64,
            });
        }
    }
    if has_filter_import(block) {
        slots[52] = craft::control("minecraft:writable_book", "Import filters from inventory");
        controls.push(Control {
            slot: 52,
            tag: FILTER_IMPORT,
        });
    }
    // Keep this action addressable when the player installs Operation in place.
    if filter_panel::has_rack(block) {
        controls.push(Control {
            slot: 24,
            tag: OP_SAMPLE,
        });
    }
    if policy.has_upgrade(filter::Upgrade::Operation) {
        slots[24] = policy
            .operation
            .item
            .as_ref()
            .map(|stack| stack.raw.clone());
        slots[25] = craft::control(
            "minecraft:comparator",
            &format!(
                "Network count {} {}",
                policy.operation.comparison.label(),
                policy.operation.limit
            ),
        );
        slots[26] = indicator("minecraft:lime_dye");
        slots[27] = indicator("minecraft:red_dye");
        slots[28] = indicator("minecraft:emerald");
    }
    slots[29] = indicator("minecraft:gold_nugget");
    slots[30] = indicator("minecraft:iron_nugget");
    controls.extend([
        Control {
            slot: 25,
            tag: OP_COMPARE,
        },
        Control {
            slot: 26,
            tag: OP_INCREASE,
        },
        Control {
            slot: 27,
            tag: OP_DECREASE,
        },
        Control {
            slot: 28,
            tag: OP_INCREASE_STACK,
        },
        Control {
            slot: 29,
            tag: PRIORITY_INCREASE,
        },
        Control {
            slot: 30,
            tag: PRIORITY_DECREASE,
        },
    ]);
    if block == "storagenetwork:process_kabel" {
        if !crafting_mode {
            for (start, tag, layout, samples) in [
                (
                    0,
                    PROCESS_INPUT_SET,
                    policy.process.input_slots,
                    &policy.patterns,
                ),
                (
                    PROCESS_OUTPUT_SLOT,
                    PROCESS_OUTPUT_SET,
                    policy.process.output_slots,
                    &policy.process.outputs,
                ),
            ] {
                for slot in 0..PROCESS_GHOSTS {
                    if let Some(index) = layout.index(samples.len(), slot) {
                        let sample = &samples[index];
                        slots[start + slot] = sample.with_count(sample.count);
                    }
                    controls.push(Control {
                        slot: (start + slot) as u8,
                        tag: tag + slot as u64,
                    });
                }
            }
        }
        slots[40] = indicator(if policy.process.always_active {
            "minecraft:lime_dye"
        } else {
            "minecraft:gray_dye"
        });
        slots[41] = craft::control("minecraft:clock", "Add cycle (Shift: 10)");
        slots[42] = craft::control("minecraft:barrier", "Clear inputs");
        slots[43] = craft::control("minecraft:lava_bucket", "Clear outputs");
        let faces = ["Down", "Up", "North", "South", "West", "East"];
        slots[44] = craft::control(
            "minecraft:hopper",
            &format!(
                "Input face: {}",
                faces[usize::from(policy.process.input_face)]
            ),
        );
        slots[46] = craft::control(
            "minecraft:dropper",
            &format!(
                "Output face: {}",
                faces[usize::from(policy.process.output_face)]
            ),
        );
        slots[47] = indicator(if crafting_mode {
            "minecraft:lime_dye"
        } else {
            "minecraft:crafting_table"
        });
        controls.extend([
            Control {
                slot: 40,
                tag: PROCESS_ALWAYS,
            },
            Control {
                slot: 41,
                tag: PROCESS_QUEUE,
            },
            Control {
                slot: 42,
                tag: PROCESS_CLEAR_INPUT,
            },
            Control {
                slot: 43,
                tag: PROCESS_CLEAR_OUTPUT,
            },
            Control {
                slot: 44,
                tag: PROCESS_INPUT_FACE,
            },
            Control {
                slot: 46,
                tag: PROCESS_OUTPUT_FACE,
            },
            Control {
                slot: 47,
                tag: PROCESS_CRAFT_MODE,
            },
        ]);
        if !crafting_mode {
            slots[48] =
                craft::control("minecraft:recovery_compass", "Restart cycle at first input");
            slots[50] = craft::control("minecraft:red_dye", "Remove cycle (Shift: 10)");
            slots[52] = craft::control("minecraft:writable_book", "Import filters from machine");
            controls.extend([
                Control {
                    slot: 48,
                    tag: PROCESS_RESET,
                },
                Control {
                    slot: 50,
                    tag: PROCESS_DEQUEUE,
                },
                Control {
                    slot: 52,
                    tag: PROCESS_IMPORT,
                },
            ]);
        }
        if crafting_mode {
            slots[48] = indicator("minecraft:arrow");
            slots[52] = indicator("minecraft:barrier");
            controls.extend([
                Control {
                    slot: 48,
                    tag: PROCESS_CRAFT_SKIP,
                },
                Control {
                    slot: 52,
                    tag: PROCESS_CRAFT_RESET,
                },
            ]);
        }
    }
    slots[45] = indicator(if policy.allowlist {
        "minecraft:lime_dye"
    } else {
        "minecraft:red_dye"
    });
    slots[49] = indicator(if policy.nbt {
        "minecraft:enchanted_book"
    } else {
        "minecraft:book"
    });
    slots[51] = indicator(if policy.needs_redstone {
        "minecraft:redstone_torch"
    } else {
        "minecraft:lever"
    });
    slots[53] = indicator("minecraft:barrier");
    controls.extend([
        Control {
            slot: 45,
            tag: FILTER_TOGGLE,
        },
        Control {
            slot: 49,
            tag: FILTER_MATCH_COMPONENTS,
        },
        Control {
            slot: 51,
            tag: FILTER_REDSTONE,
        },
        Control {
            slot: 53,
            tag: FILTER_CLEAR,
        },
    ]);
    let session = Session {
        site,
        dimension: dimension.into(),
        owner: player.name().into(),
        page: search::Page::default(),
        visible: Arc::default(),
        created: moddedmc_api::tick_count(),
        remote: None,
        incarnation: snapshot.incarnation,
        block_state: snapshot.state,
        filter_id: Some(block),
        filter_snapshot: Some(snapshot.nbt),
    };
    let managed = filter_panel::managed(block, &policy);
    let limit = policy
        .has_upgrade(filter::Upgrade::Operation)
        .then_some(policy.operation.limit);
    let layout =
        filter_panel::layout(block).filter(|_| !filter_panel::supports_number(block) || managed);
    if layout.is_some() {
        slots[filter_panel::STATE] = filter_panel::marker(&policy);
    }
    if managed && let Some(id) = refresh {
        // Reopening a managed view settles its cursor, even for a ghost click.
        return filter_panel::refresh(player, world, id, session, &slots, limit);
    }
    let session_id = NEXT_SESSION.fetch_add(1, Ordering::Relaxed);
    let Ok(mut sessions) = SESSIONS.lock() else {
        return false;
    };
    let now = moddedmc_api::tick_count();
    sessions.retain(|_, other| {
        other.owner != session.owner && now.saturating_sub(other.created) < SESSION_TTL
    });
    sessions.insert(session_id, session);
    drop(sessions);
    let title = if block == "storagenetwork:process_kabel" && crafting_mode {
        format!(
            "Crafter pattern ({} queued) | Click with item to set, empty to clear",
            policy.process.pending
        )
    } else if block == "storagenetwork:process_kabel" {
        let phase = match policy.process.phase {
            filter::ProcessPhase::Exporting => "export",
            filter::ProcessPhase::Importing => "import",
        };
        let count = if policy.process.always_active {
            "INF".to_owned()
        } else {
            policy.process.pending.to_string()
        };
        inventory_menu::layout_title(
            "storagenetwork:processing",
            &format!("Process {phase} #{} pending {count}", policy.process.index),
        )
    } else {
        format!(
            "Storage Filter - {} / {} / {} / P{} / OP {}",
            if policy.allowlist { "Allow" } else { "Deny" },
            if policy.nbt { "Exact" } else { "Item" },
            if policy.needs_redstone {
                "Powered"
            } else {
                "Always"
            },
            policy.priority,
            if policy.has_upgrade(filter::Upgrade::Operation) {
                format!(
                    "{} {}",
                    policy.operation.comparison.label(),
                    policy.operation.limit
                )
            } else {
                "unset".to_string()
            },
        )
    };
    let title = if let Some(layout) = layout {
        inventory_menu::layout_title(layout, &title)
    } else {
        title
    };
    // Preserve both the button and shift state, including on empty ghost cells.
    let mut tags = [0u8; MENU_SLOTS * 8];
    let mut samples = 0u64;
    for control in &controls {
        let start = usize::from(control.slot) * 8;
        tags[start..start + 8].copy_from_slice(&control.tag.to_le_bytes());
        samples |= 1 << control.slot;
    }
    let opened = if managed {
        filter_panel::open(
            player, world, session_id, &title, &controls, &tags, slots, limit,
        )
    } else {
        api.catalogue.open(
            player,
            api.kind,
            session_id,
            &title,
            GhostSlots {
                world,
                rows: 6,
                samples,
                context: &tags,
            },
            || Some(slots),
        )
    };
    if !opened && let Ok(mut sessions) = SESSIONS.lock() {
        sessions.remove(&session_id);
    }
    opened
}

/// The Java Drawer is a visual item imprint into the network, not a local
/// inventory. The stock-client menu maps its left-punch extraction gesture to
/// explicit one-item/stack request buttons, avoiding accidental block mining.
fn show_drawer(player: &Player<'_>, world: World<'_>, site: Pos) -> bool {
    const BLOCK: &str = "storagenetwork:drawer";
    let Some(api) = RUNTIME.get().copied() else {
        return false;
    };
    let Some(dimension) = world.dimension_id() else {
        return false;
    };
    if !within_reach(player, dimension, site) || !is_current_block(api, world, site, BLOCK) {
        return false;
    }
    let Some(snapshot) = world.entity_snapshot(site) else {
        return false;
    };
    let Some(policy) = filter::load(world, site, BLOCK) else {
        return false;
    };
    let Some(net) = graph(api, world, site).ok() else {
        return false;
    };
    let mut slots = vec![None; MENU_SLOTS];
    let mut count = 0u32;
    if let Some(locked) = policy.patterns.first() {
        slots[22] = locked.with_count(1);
        let store = live(api, world);
        if let Some(stacks) = inventory::linked_list(&store, &net) {
            for stack in stacks {
                if stack.item.same_item(locked) {
                    count = count.saturating_add(stack.available.min(u64::from(u32::MAX)) as u32);
                }
            }
        }
    }
    slots[45] = indicator("minecraft:iron_nugget");
    slots[46] = indicator("minecraft:iron_ingot");
    slots[53] = indicator("minecraft:barrier");
    let controls = [
        Control {
            slot: 45,
            tag: DRAWER_EXTRACT_ONE,
        },
        Control {
            slot: 46,
            tag: DRAWER_EXTRACT_STACK,
        },
        Control {
            slot: 53,
            tag: DRAWER_CLEAR_LOCK,
        },
    ];
    let session_id = NEXT_SESSION.fetch_add(1, Ordering::Relaxed);
    let session = Session {
        site,
        dimension: dimension.into(),
        owner: player.name().into(),
        page: search::Page::default(),
        visible: Arc::default(),
        created: moddedmc_api::tick_count(),
        remote: None,
        incarnation: snapshot.incarnation,
        block_state: snapshot.state,
        filter_id: Some(BLOCK),
        filter_snapshot: Some(snapshot.nbt),
    };
    let Ok(mut sessions) = SESSIONS.lock() else {
        return false;
    };
    let now = moddedmc_api::tick_count();
    sessions.retain(|_, other| {
        other.owner != session.owner && now.saturating_sub(other.created) < SESSION_TTL
    });
    sessions.insert(session_id, session);
    drop(sessions);
    let opened = api.menus.open(
        player,
        api.kind,
        session_id,
        &format!("Storage Drawer - {} available", count),
        ActionSlots {
            world,
            access: &[Access {
                take: false,
                insert: false,
            }; MENU_SLOTS],
            controls: &controls,
        },
        || Some(slots),
    );
    if !opened && let Ok(mut sessions) = SESSIONS.lock() {
        sessions.remove(&session_id);
    }
    opened
}

fn is_current_block(api: Runtime, world: World<'_>, site: Pos, block: &str) -> bool {
    let mut states = [content::UNLOADED_STATE];
    world.read(&[site], &mut states)
        && blocks::kind(api.content, states[0]).is_some_and(|(current, _)| current.id == block)
}

fn indicator(id: &str) -> Option<Vec<u8>> {
    use fastnbt::Value;
    let data = HashMap::from([
        ("id".to_string(), Value::String(id.to_string())),
        ("count".to_string(), Value::Int(1)),
        ("components".to_string(), Value::Compound(HashMap::new())),
    ]);
    fastnbt::to_bytes(&data).ok()
}

fn is_remote_item(id: &str) -> bool {
    matches!(
        id,
        "storagenetwork:inventory_remote"
            | "storagenetwork:crafting_remote"
            | "storagenetwork:expanded_remote"
            | "storagenetwork:collector_remote"
            | "storagenetwork:picker_remote"
            | "storagenetwork:builder_remote"
    )
}

fn remote_defaults() -> Result<Vec<u8>, RegistrationError> {
    use fastnbt::Value;
    // All six released tools call stacksTo(1); inheriting the compass carrier's
    // stack size would leave a crafted stack that cannot be bound individually.
    fastnbt::to_bytes(&HashMap::from([
        ("id", Value::String("minecraft:compass".into())),
        (
            "components",
            Value::Compound(HashMap::from([(
                "minecraft:max_stack_size".into(),
                Value::Int(1),
            )])),
        ),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)
}

fn opens_remote_menu(id: &str) -> bool {
    matches!(
        id,
        "storagenetwork:inventory_remote"
            | "storagenetwork:crafting_remote"
            | "storagenetwork:expanded_remote"
    )
}

fn encode_binding(previous: Option<&[u8]>, dimension: &str, site: Pos) -> Option<Vec<u8>> {
    use fastnbt::Value;
    // DimPos.putPos updates the existing CUSTOM_DATA compound, preserving
    // collector enablement, builder selection, and remote preferences.
    let mut fields: HashMap<String, Value> = match previous {
        Some(bytes) => fastnbt::from_bytes(bytes).ok()?,
        None => HashMap::new(),
    };
    fields.extend([
        ("Version".to_string(), Value::Int(1)),
        ("Dimension".to_string(), Value::String(dimension.into())),
        ("X".to_string(), Value::Int(site.x)),
        ("Y".to_string(), Value::Int(site.y)),
        ("Z".to_string(), Value::Int(site.z)),
    ]);
    fastnbt::to_bytes(&fields).ok()
}

fn decode_binding(data: &[u8]) -> Option<(String, Pos)> {
    use fastnbt::Value;
    let fields: HashMap<String, Value> = fastnbt::from_bytes(data).ok()?;
    if fields.get("Version") != Some(&Value::Int(1)) {
        return None;
    }
    let Value::String(dimension) = fields.get("Dimension")? else {
        return None;
    };
    if dimension.is_empty() || dimension.len() > 256 {
        return None;
    }
    let coordinate = |key| match fields.get(key) {
        Some(Value::Int(value)) => Some(*value),
        _ => None,
    };
    Some((
        dimension.clone(),
        Pos {
            x: coordinate("X")?,
            y: coordinate("Y")?,
            z: coordinate("Z")?,
        },
    ))
}

fn use_remote(ctx: &mut UseItem<'_>) -> UseResult {
    // Collector, picker and builder are bindable tools, not ItemRemote menus.
    if !opens_remote_menu(ctx.item) {
        return UseResult::Pass;
    }
    let Some(entity) = ctx.player else {
        return UseResult::Fail;
    };
    let (Some(player), Some(item)) = (
        entity.as_player(),
        ctx.stack.read().and_then(|raw| stack::Stack::parse(&raw)),
    ) else {
        return UseResult::Fail;
    };
    if remote::hand(entity, &item).is_some_and(|slot| open_remote(&player, ctx.world, slot, &item))
    {
        UseResult::Consume
    } else {
        UseResult::Success
    }
}

/// RemoteHelpers.openRemote, shared by right-click and the remote keybind.
fn open_remote(
    player: &Player<'_>,
    world: World<'_>,
    slot: collector::Held,
    item: &stack::Stack,
) -> bool {
    let Some(remote) = remote::Remote::bound(slot, item) else {
        player.action_bar("Storage remote is not connected");
        moddedmc_api::info("storagenetwork: right-click a network root to bind this remote");
        return false;
    };
    let root = remote.target.pos;
    let threshold = settings::active().remote_threshold;
    if threshold != -1
        && player.with_entity_context(|_, entity| {
            entity
                .view()
                .is_some_and(|view| settings::in_remote_range(view.position, root, threshold))
        }) != Some(true)
    {
        player.action_bar("Storage remote is out of range");
        return false;
    }
    let expanded = item.id == "storagenetwork:expanded_remote";
    let opened = if expanded || item.id == "storagenetwork:crafting_remote" {
        craft::open(player, world, root, Some(remote), expanded)
    } else {
        show_catalogue(
            player,
            world,
            root,
            search::Page::default(),
            Some(remote),
            None,
            None,
        )
    };
    if opened {
        true
    } else {
        player.action_bar("Storage network not found");
        moddedmc_api::info("storagenetwork: remote target missing, unloaded or disconnected");
        false
    }
}

fn used(ctx: &mut UseBlock<'_>) -> BlockUseResult {
    let Some(api) = RUNTIME.get().copied() else {
        return BlockUseResult::Fail;
    };
    if !ctx.main_hand {
        return BlockUseResult::Pass;
    }
    let Some((def, _)) = blocks::kind(api.content, ctx.state) else {
        return BlockUseResult::Pass;
    };
    // A right-click callback can race block removal/replacement. Bind this action to the
    // currently loaded block identity before touching any attached inventory or saved policy.
    if !is_current_block(api, ctx.world, ctx.position, def.id) {
        return BlockUseResult::Fail;
    }
    let Some(player) = ctx.player.and_then(|entity| entity.as_player()) else {
        return BlockUseResult::Fail;
    };
    if matches!(def.role, Role::Cradle | Role::Receiver) {
        let menu = match def.role {
            Role::Receiver => holder_menu::Kind::Receiver,
            _ => holder_menu::Kind::Cradle,
        };
        return if ctx.with_item {
            BlockUseResult::TryEmptyHand
        } else if menu.open(&player, ctx.world, ctx.position) {
            BlockUseResult::Success
        } else {
            BlockUseResult::Fail
        };
    }
    if def.id == "storagenetwork:drawer" {
        if ctx.with_item && ctx.stack.count() > 0 {
            let Some(original) = ctx.stack.read() else {
                return BlockUseResult::Fail;
            };
            let Some(item) = stack::Stack::parse(&original) else {
                return BlockUseResult::Fail;
            };
            let Ok(_guard) = OPERATIONS.lock() else {
                return BlockUseResult::Fail;
            };
            let Some(mut policy) = filter::load(ctx.world, ctx.position, def.id) else {
                return BlockUseResult::Fail;
            };
            // Upstream only imprints normally stackable items. The imprint is
            // one ghost item; the real held item remains in the player's hand.
            let stackable = api
                .stacks
                .info(&original)
                .is_some_and(|info| info.max_count > 1);
            if ctx.sneaking || policy.patterns.is_empty() {
                if !stackable {
                    ctx.action_bar("Storage Drawer only imprints stackable items");
                    return BlockUseResult::Success;
                }
                let Some(locked_raw) = item.with_count(1) else {
                    return BlockUseResult::Fail;
                };
                let Some(locked) = stack::Stack::parse(&locked_raw) else {
                    return BlockUseResult::Fail;
                };
                if !filter::update(ctx.world, ctx.position, def.id, |stored| {
                    stored.patterns.clear();
                    stored.patterns.push(locked.clone());
                    true
                }) {
                    return BlockUseResult::Fail;
                }
                if ctx.sneaking {
                    ctx.action_bar("Storage Drawer imprinted without consuming item");
                    return BlockUseResult::Success;
                }
                policy.patterns.clear();
                policy.patterns.push(locked);
            }
            let Some(locked) = policy.patterns.first() else {
                return BlockUseResult::Fail;
            };
            if item.id != locked.id {
                ctx.action_bar("Storage Drawer is imprinted with a different item");
                return BlockUseResult::Success;
            }
            let Ok(net) = graph(api, ctx.world, ctx.position) else {
                ctx.action_bar("Connect drawer to a unique root and storage link");
                return BlockUseResult::Success;
            };
            let Some(left) = inventory::insert_links(&live(api, ctx.world), &net, &original, false)
            else {
                return BlockUseResult::Fail;
            };
            let remaining = if left.is_empty() {
                0
            } else {
                let Some(rest) = stack::Stack::parse(&left) else {
                    return BlockUseResult::Fail;
                };
                if !rest.same_item(&item) || rest.count > item.count {
                    return BlockUseResult::Fail;
                }
                rest.count
            };
            let accepted = item.count - remaining;
            if accepted > 0 {
                comparator::mark_root(&net.root);
            }
            if !ctx.creative {
                ctx.stack.shrink(accepted);
            }
            ctx.action_bar(&format!("Drawer stored {accepted} items"));
            return BlockUseResult::Success;
        }
        if ctx.with_item {
            return BlockUseResult::TryEmptyHand;
        }
        if ctx.sneaking {
            let Ok(_guard) = OPERATIONS.lock() else {
                return BlockUseResult::Fail;
            };
            let cleared = filter::update(ctx.world, ctx.position, def.id, |policy| {
                if policy.patterns.is_empty() {
                    return false;
                }
                policy.patterns.clear();
                true
            });
            ctx.action_bar(if cleared {
                "Drawer imprint cleared"
            } else {
                "Drawer already empty"
            });
            return BlockUseResult::Success;
        }
        if !show_drawer(&player, ctx.world, ctx.position) {
            ctx.action_bar("Connect drawer to a storage network");
        }
        return BlockUseResult::Success;
    }
    if def.role == Role::Process {
        if ctx.with_item && ctx.stack.count() > 0 {
            let Some(item) = ctx
                .stack
                .read()
                .and_then(|bytes| stack::Stack::parse(&bytes))
            else {
                return BlockUseResult::Fail;
            };
            let Ok(_guard) = OPERATIONS.lock() else {
                return BlockUseResult::Fail;
            };
            if let Some(upgrade) = filter::Upgrade::from_item(&item.id) {
                if filter_panel::install_held(api, ctx, def.id, &item, upgrade) {
                    ctx.action_bar("Processing cable upgrade installed");
                } else {
                    ctx.action_bar("Processing upgrade rack full");
                }
                return BlockUseResult::Success;
            }
            let crafting_mode = filter::load(ctx.world, ctx.position, def.id)
                .is_some_and(|policy| !policy.process.crafting_grid.is_empty());
            let updated = filter::update(ctx.world, ctx.position, def.id, |policy| {
                if item.count > 64
                    || !process_can_reconfigure(api, ctx.world, ctx.position, &policy.process)
                {
                    return false;
                }
                if !policy.process.crafting_grid.is_empty() {
                    let index = usize::from(policy.process.crafting_cursor);
                    if index >= 9 || policy.process.crafting_grid[index].is_some() {
                        return false;
                    }
                    policy.process.set_crafting_cell(index, Some(&item))
                } else {
                    let nbt = policy.nbt;
                    let (layout, samples) = policy.samples_mut(ctx.sneaking);
                    if samples
                        .iter()
                        .any(|s| s.id == item.id && (!nbt || s.same_item(&item)))
                    {
                        return false;
                    }
                    layout
                        .first_empty(samples.len())
                        .is_some_and(|slot| layout.insert(samples, slot, item.clone()))
                }
            });
            ctx.action_bar(if updated {
                if crafting_mode {
                    "Crafter pattern cell recorded"
                } else if ctx.sneaking {
                    "Processing output requirement recorded"
                } else {
                    "Processing ingredient requirement recorded"
                }
            } else if filter::load(ctx.world, ctx.position, def.id).is_some_and(|policy| {
                !process_can_reconfigure(api, ctx.world, ctx.position, &policy.process)
            }) {
                "Finish the current processing cycle before changing its recipe"
            } else if crafting_mode {
                "Crafter pattern cursor is full or that cell is occupied"
            } else {
                "Processing requirement unchanged or full"
            });
            return BlockUseResult::Success;
        }
        if ctx.with_item {
            return BlockUseResult::TryEmptyHand;
        }
        if !show_filter(&player, ctx.world, ctx.position, def.id, None) {
            ctx.action_bar("Processing cable unavailable");
        }
        return BlockUseResult::Success;
    }
    if matches!(
        def.id,
        "storagenetwork:collector"
            | "storagenetwork:storage_kabel"
            | "storagenetwork:filter_kabel"
            | "storagenetwork:import_filter_kabel"
            | "storagenetwork:import_kabel"
            | "storagenetwork:export_kabel"
    ) {
        if ctx.with_item && ctx.stack.count() > 0 {
            let Some(item) = ctx
                .stack
                .read()
                .and_then(|bytes| stack::Stack::parse(&bytes))
            else {
                return BlockUseResult::Fail;
            };
            let Ok(_guard) = OPERATIONS.lock() else {
                return BlockUseResult::Fail;
            };
            if let Some(upgrade) = filter::Upgrade::from_item(&item.id) {
                if !matches!(def.role, Role::Import | Role::Export) {
                    ctx.action_bar("Upgrades apply to import or export cables");
                    return BlockUseResult::Success;
                }
                if filter_panel::install_held(api, ctx, def.id, &item, upgrade) {
                    ctx.action_bar("Storage cable upgrade installed");
                } else {
                    ctx.action_bar("Upgrade rack is full or unavailable");
                }
                return BlockUseResult::Success;
            }
            if ctx.sneaking
                && filter::load(ctx.world, ctx.position, def.id)
                    .is_some_and(|policy| policy.has_upgrade(filter::Upgrade::Operation))
            {
                if filter::update(ctx.world, ctx.position, def.id, |policy| {
                    policy.configure_operation(Some(item.clone()))
                }) {
                    ctx.action_bar(
                        "Operation condition item configured; set its limit in the cable menu",
                    );
                } else {
                    ctx.action_bar("Operation condition unchanged");
                }
                return BlockUseResult::Success;
            }
            if filter::update(ctx.world, ctx.position, def.id, |policy| {
                if ctx.sneaking {
                    policy.remove(&item)
                } else {
                    policy.add(&item)
                }
            }) {
                ctx.action_bar(if ctx.sneaking {
                    "Storage filter item removed"
                } else {
                    "Storage filter item added"
                });
                return BlockUseResult::Success;
            }
            ctx.action_bar("Storage filter unchanged or full");
            return BlockUseResult::Success;
        }
        if ctx.with_item {
            return BlockUseResult::TryEmptyHand;
        }
        if !show_filter(&player, ctx.world, ctx.position, def.id, None) {
            ctx.action_bar("Storage filter unavailable");
        }
        return BlockUseResult::Success;
    }
    if def.role == Role::Request {
        if ctx.sneaking && ctx.with_item && ctx.stack.count() > 0 {
            let Some(original) = ctx.stack.read() else {
                return BlockUseResult::Fail;
            };
            let Some(initial) = stack::Stack::parse(&original) else {
                return BlockUseResult::Fail;
            };
            let Ok(_guard) = OPERATIONS.lock() else {
                return BlockUseResult::Fail;
            };
            let Ok(net) = graph(api, ctx.world, ctx.position) else {
                ctx.action_bar("Storage network has no unique connected root");
                return BlockUseResult::Success;
            };
            let Some(left) = inventory::insert_links(&live(api, ctx.world), &net, &original, false)
            else {
                return BlockUseResult::Fail;
            };
            let remaining = if left.is_empty() {
                0
            } else {
                let Some(rem) = stack::Stack::parse(&left) else {
                    return BlockUseResult::Fail;
                };
                if !rem.same_item(&initial) || rem.count > initial.count {
                    return BlockUseResult::Fail;
                }
                rem.count
            };
            let accepted = initial.count - remaining;
            ctx.stack.shrink(accepted);
            if accepted > 0 {
                comparator::mark_root(&net.root);
            }
            ctx.action_bar(&format!("Stored {accepted} items"));
            return BlockUseResult::Success;
        }
        if ctx.with_item {
            return BlockUseResult::TryEmptyHand;
        }
        let expanded = def.id == "storagenetwork:request_expanded";
        let opened = if expanded || def.id == "storagenetwork:request" {
            craft::open(&player, ctx.world, ctx.position, None, expanded)
        } else {
            show_catalogue(
                &player,
                ctx.world,
                ctx.position,
                search::Page::default(),
                None,
                None,
                None,
            )
        };
        return if opened {
            BlockUseResult::Success
        } else {
            ctx.action_bar("Connect a root and at least one link cable to a chest");
            BlockUseResult::Success
        };
    }
    if def.role == Role::Root
        && ctx.with_item
        && let Some(held) = ctx.stack.read().and_then(|data| stack::Stack::parse(&data))
    {
        if held.id == receiver::ID {
            return receiver::bind(ctx, held);
        }
        if held.count != 1 || !is_remote_item(&held.id) {
            return BlockUseResult::TryEmptyHand;
        }
        let Some(dimension) = ctx.world.dimension_id() else {
            return BlockUseResult::Fail;
        };
        let previous = ctx.stack.data();
        let Some(encoded) = encode_binding(previous.as_deref(), dimension, ctx.position) else {
            return BlockUseResult::Fail;
        };
        if ctx.stack.set_data(&encoded) {
            ctx.action_bar("Storage remote bound to network root");
            return BlockUseResult::Success;
        }
        return BlockUseResult::Fail;
    }
    if ctx.with_item {
        return BlockUseResult::TryEmptyHand;
    }
    if def.role == Role::Root {
        let message = match graph(api, ctx.world, ctx.position) {
            Ok(net) => format!(
                "Storage network root at {},{},{}: {} nodes, {} linked interfaces",
                net.root.pos.x,
                net.root.pos.y,
                net.root.pos.z,
                net.local.nodes.len() + net.remote.values().map(|s| s.nodes.len()).sum::<usize>(),
                net.local.endpoints.len()
                    + net
                        .remote
                        .values()
                        .map(|s| s.endpoints.len())
                        .sum::<usize>()
            ),
            Err(err) => format!("Storage network: {err:?}"),
        };
        ctx.action_bar(&message);
    } else {
        ctx.action_bar("Connect this cable to a single storage network root");
    }
    BlockUseResult::Success
}

fn catalogue_valid(ctx: Validity<'_>) -> bool {
    SESSIONS.lock().ok().is_some_and(|sessions| {
        sessions.get(&ctx.inventory).is_some_and(|session| {
            session.owner == ctx.player.name()
                && accessible(
                    &ctx.player,
                    &session.dimension,
                    session.site,
                    session.remote.is_some(),
                )
        })
    })
}

fn catalogue_click(ctx: GhostClick<'_>) {
    if ctx.context.len() == MENU_SLOTS * 8 {
        if ctx.kind == GhostClickKind::Drag || !matches!(ctx.button, 0 | 1) {
            return;
        }
        let tag = if ctx.player_slot.is_some() && ctx.kind == GhostClickKind::QuickMove {
            UPGRADE_INSERT
        } else if let Some(slot) = ctx.slot.filter(|&slot| slot < MENU_SLOTS) {
            let mut bytes = [0u8; 8];
            bytes.copy_from_slice(&ctx.context[slot * 8..slot * 8 + 8]);
            u64::from_le_bytes(bytes)
        } else {
            return;
        };
        apply_action(
            Action {
                player: ctx.player,
                world: ctx.world,
                inventory: ctx.inventory,
                tag,
                quick_move: ctx.kind == GhostClickKind::QuickMove,
            },
            Some(ctx),
        );
        return;
    }
    if !ctx.context.is_empty() {
        craft::catalogue_click(ctx);
        return;
    }
    let Some(slot) = ctx.slot else {
        return;
    };
    let tag = if let Some(index) = ctx.panel_cell() {
        index as u64
    } else {
        match slot {
            45 => PREVIOUS,
            49 => SORT_NEXT,
            50 => SORT_DOWN,
            craft::FOCUS_SLOT => preferences::FOCUS_TAG,
            craft::SYNC_SLOT => preferences::SYNC_TAG,
            53 => NEXT,
            n if n < VISIBLE
                || (ctx.player_slot.is_some() && ctx.kind == GhostClickKind::QuickMove) =>
            {
                n as u64
            }
            _ => return,
        }
    };
    if ctx.kind == GhostClickKind::Drag || (tag >= PREVIOUS && ctx.kind != GhostClickKind::Pickup) {
        return;
    }
    apply_action(
        Action {
            player: ctx.player,
            world: ctx.world,
            inventory: ctx.inventory,
            tag,
            quick_move: ctx.kind == GhostClickKind::QuickMove,
        },
        Some(ctx),
    );
}

fn action(ctx: Action<'_>) {
    apply_action(ctx, None);
}

fn apply_action(ctx: Action<'_>, click: Option<GhostClick<'_>>) {
    let Some(api) = RUNTIME.get().copied() else {
        return;
    };
    let mut session = match SESSIONS
        .lock()
        .ok()
        .and_then(|sessions| sessions.get(&ctx.inventory).cloned())
    {
        Some(session) => session,
        None => return,
    };
    if session.owner != ctx.player.name()
        || moddedmc_api::tick_count().saturating_sub(session.created) > SESSION_TTL
        || !accessible(
            &ctx.player,
            &session.dimension,
            session.site,
            session.remote.is_some(),
        )
    {
        return;
    }
    if let Some(block) = session.filter_id {
        // Lock before reading the incarnation and policy snapshot. Otherwise a
        // simultaneous menu action could change the cable after validation but
        // before this action applies to the new policy.
        let Ok(_guard) = OPERATIONS.lock() else {
            return;
        };
        let valid = is_current_block(api, ctx.world, session.site, block)
            && ctx
                .world
                .entity_snapshot(session.site)
                .is_some_and(|snapshot| {
                    snapshot.state == session.block_state
                        && snapshot.incarnation == session.incarnation
                        && session.filter_snapshot.as_deref() == Some(snapshot.nbt.as_slice())
                });
        if !valid {
            return;
        }
        let changed = if block == "storagenetwork:drawer"
            && matches!(ctx.tag, DRAWER_EXTRACT_ONE | DRAWER_EXTRACT_STACK)
        {
            let Some(locked) = filter::load(ctx.world, session.site, block)
                .and_then(|policy| policy.patterns.into_iter().next())
            else {
                return;
            };
            let Ok(net) = graph(api, ctx.world, session.site) else {
                return;
            };
            let store = live(api, ctx.world);
            let amount = if ctx.tag == DRAWER_EXTRACT_ONE {
                RequestAmount::One
            } else {
                RequestAmount::Stack
            };
            let max = api
                .stacks
                .info(&locked.raw)
                .map_or(64, |info| info.max_count.max(1));
            let Some(cursor) = api.cursor.get(&ctx.player, api.kind, ctx.inventory) else {
                return;
            };
            let delivered = inventory::withdraw(
                &store,
                &net,
                &locked,
                amount,
                max,
                inventory::Delivery {
                    transfer: api.linked,
                    player: ctx.player,
                    menu: (api.kind, ctx.inventory),
                    cursor: &cursor,
                    into_inventory: true,
                },
            );
            if delivered == 0 {
                ctx.player.action_bar("Drawer item unavailable");
                return;
            }
            ctx.player.action_bar("Drawer delivered requested items");
            comparator::mark_root(&net.root);
            true
        } else if block == "storagenetwork:drawer" && ctx.tag == DRAWER_CLEAR_LOCK {
            filter::update(ctx.world, session.site, block, |policy| {
                if policy.patterns.is_empty() {
                    return false;
                }
                policy.patterns.clear();
                true
            })
        } else if ctx.tag == FILTER_IMPORT && has_filter_import(block) {
            let Some(node) = blocks::node(api.content, session.block_state) else {
                return;
            };
            let Some(target) = neighbor(session.site, node.face) else {
                return;
            };
            let Some(source) = api.containers.at(ctx.world, target, node.face ^ 1) else {
                return;
            };
            filter::update(ctx.world, session.site, block, |policy| {
                policy.import_samples(&source).is_some()
            })
        } else if ctx.tag == FILTER_TOGGLE {
            filter::update(ctx.world, session.site, block, |policy| {
                policy.allowlist = !policy.allowlist;
                true
            })
        } else if ctx.tag == FILTER_MATCH_COMPONENTS {
            filter::update(ctx.world, session.site, block, |policy| {
                if block == "storagenetwork:process_kabel"
                    && !process_can_reconfigure(api, ctx.world, session.site, &policy.process)
                {
                    return false;
                }
                policy.nbt = !policy.nbt;
                true
            })
        } else if ctx.tag == FILTER_REDSTONE {
            filter::update(ctx.world, session.site, block, |policy| {
                policy.needs_redstone = !policy.needs_redstone;
                true
            })
        } else if ctx.tag == PRIORITY_INCREASE || ctx.tag == PRIORITY_DECREASE {
            filter::update(ctx.world, session.site, block, |policy| {
                let next = if ctx.tag == PRIORITY_INCREASE {
                    policy.priority.saturating_add(1).min(1000)
                } else {
                    policy.priority.saturating_sub(1).max(-1000)
                };
                if next == policy.priority {
                    return false;
                }
                policy.priority = next;
                true
            })
        } else if block == "storagenetwork:process_kabel"
            && matches!(
                ctx.tag,
                PROCESS_ALWAYS
                    | PROCESS_RESET
                    | PROCESS_QUEUE
                    | PROCESS_CLEAR_INPUT
                    | PROCESS_CLEAR_OUTPUT
                    | PROCESS_INPUT_FACE
                    | PROCESS_OUTPUT_FACE
                    | PROCESS_CRAFT_MODE
                    | PROCESS_CRAFT_SKIP
                    | PROCESS_CRAFT_RESET
                    | PROCESS_DEQUEUE
                    | PROCESS_IMPORT
            )
        {
            filter::update(ctx.world, session.site, block, |policy| {
                match ctx.tag {
                    PROCESS_ALWAYS => {
                        policy.process.toggle_always_active();
                    }
                    PROCESS_RESET => {
                        // Java resets only on a phase change. A stack in transit
                        // still belongs to the original stage until delivered.
                        if !policy.process.crafting_grid.is_empty()
                            || policy.process.phase == filter::ProcessPhase::Exporting
                            || policy.process.escrow.is_some()
                        {
                            return false;
                        }
                        policy.process.phase = filter::ProcessPhase::Exporting;
                        policy.process.index = 0;
                        policy.process.progress = 0;
                    }
                    PROCESS_QUEUE => {
                        let configured = if policy.process.crafting_grid.is_empty() {
                            !policy.patterns.is_empty() && !policy.process.outputs.is_empty()
                        } else {
                            process_target(api, ctx.world, session.site).is_some_and(|target| {
                                is_vanilla_crafter(api, ctx.world, target) == Some(true)
                                    && has_crafter_inventory(
                                        api,
                                        ctx.world,
                                        target,
                                        policy.process.input_face,
                                    )
                            }) && process::recipe_grid(&policy.process.crafting_grid)
                                .and_then(|grid| api.crafting.match_recipe(ctx.world, 3, 3, &grid))
                                .and_then(|recipe| stack::Stack::parse(&recipe.result))
                                .is_some()
                        };
                        if !configured {
                            return false;
                        }
                        let step = if ctx.quick_move { 10 } else { 1 };
                        policy.process.pending = policy
                            .process
                            .pending
                            .saturating_add(step)
                            .min(i32::MAX as u32);
                    }
                    PROCESS_DEQUEUE => {
                        // Do not strand items already staged in the machine.
                        let in_flight = if policy.process.crafting_grid.is_empty() {
                            !policy.process.can_reconfigure()
                        } else {
                            policy.process.crafting_loaded
                        };
                        let floor = u32::from(in_flight && !policy.process.always_active);
                        if policy.process.pending <= floor {
                            return false;
                        }
                        let step = if ctx.quick_move { 10 } else { 1 };
                        policy.process.pending =
                            policy.process.pending.saturating_sub(step).max(floor);
                    }
                    PROCESS_IMPORT => {
                        if !policy.process.crafting_grid.is_empty()
                            || !process_can_reconfigure(
                                api,
                                ctx.world,
                                session.site,
                                &policy.process,
                            )
                        {
                            return false;
                        }
                        let Some(target) = process_target(api, ctx.world, session.site) else {
                            return false;
                        };
                        let input =
                            machine_ghosts(api, ctx.world, target, policy.process.input_face);
                        let output =
                            machine_ghosts(api, ctx.world, target, policy.process.output_face);
                        if input.is_none() && output.is_none() {
                            return false;
                        }
                        policy.patterns = input.unwrap_or_default();
                        policy.process.outputs = output.unwrap_or_default();
                        policy.process.input_slots = Default::default();
                        policy.process.output_slots = Default::default();
                        policy.process.phase = filter::ProcessPhase::Exporting;
                        policy.process.index = 0;
                        policy.process.progress = 0;
                    }
                    PROCESS_CLEAR_INPUT => {
                        if !process_can_reconfigure(api, ctx.world, session.site, &policy.process) {
                            return false;
                        }
                        if !policy.process.crafting_grid.is_empty() {
                            policy.process.crafting_grid.fill(None);
                            policy.process.crafting_cursor = 0;
                        } else {
                            if policy.patterns.is_empty() {
                                return false;
                            }
                            policy.patterns.clear();
                            policy.process.input_slots = Default::default();
                            policy.process.phase = filter::ProcessPhase::Exporting;
                            policy.process.index = 0;
                            policy.process.progress = 0;
                        }
                    }
                    PROCESS_CLEAR_OUTPUT => {
                        if !policy.process.crafting_grid.is_empty()
                            || policy.process.outputs.is_empty()
                            || !process_can_reconfigure(
                                api,
                                ctx.world,
                                session.site,
                                &policy.process,
                            )
                        {
                            return false;
                        }
                        policy.process.outputs.clear();
                        policy.process.output_slots = Default::default();
                        policy.process.phase = filter::ProcessPhase::Exporting;
                        policy.process.index = 0;
                        policy.process.progress = 0;
                    }
                    PROCESS_INPUT_FACE => {
                        if !process_can_reconfigure(api, ctx.world, session.site, &policy.process) {
                            return false;
                        }
                        policy.process.input_face = (policy.process.input_face + 1) % 6;
                    }
                    PROCESS_OUTPUT_FACE => {
                        if !process_can_reconfigure(api, ctx.world, session.site, &policy.process) {
                            return false;
                        }
                        policy.process.output_face = (policy.process.output_face + 1) % 6;
                    }
                    PROCESS_CRAFT_MODE => {
                        if policy.process.pending != 0
                            || !process_can_reconfigure(
                                api,
                                ctx.world,
                                session.site,
                                &policy.process,
                            )
                        {
                            return false;
                        }
                        if policy.process.crafting_grid.is_empty() {
                            policy.process.crafting_grid = vec![None; 9];
                            policy.process.crafting_cursor = 0;
                        } else {
                            policy.process.crafting_grid.clear();
                            policy.process.crafting_cursor = 0;
                            policy.process.crafting_loaded = false;
                        }
                    }
                    PROCESS_CRAFT_SKIP => {
                        if policy.process.crafting_grid.len() != 9
                            || !process_can_reconfigure(
                                api,
                                ctx.world,
                                session.site,
                                &policy.process,
                            )
                            || policy.process.crafting_cursor >= 9
                        {
                            return false;
                        }
                        policy.process.crafting_cursor += 1;
                    }
                    PROCESS_CRAFT_RESET => {
                        if policy.process.crafting_grid.len() != 9
                            || policy.process.crafting_loaded
                            || !crafter_grid_is_empty(api, ctx.world, session.site, &policy.process)
                        {
                            return false;
                        }
                        policy.process.crafting_grid.fill(None);
                        policy.process.crafting_cursor = 0;
                        policy.process.pending = 0;
                    }
                    _ => return false,
                }
                true
            })
        } else if block == "storagenetwork:process_kabel"
            && (PROCESS_CRAFT_CELL..PROCESS_CRAFT_CELL + 9).contains(&ctx.tag)
        {
            let Some(click) = click else { return };
            let held = match click.cursor {
                Some(raw) => {
                    let Some(item) = stack::Stack::parse(raw) else {
                        return;
                    };
                    Some(item)
                }
                None => None,
            };
            filter::update(ctx.world, session.site, block, |policy| {
                process_can_reconfigure(api, ctx.world, session.site, &policy.process)
                    && policy
                        .process
                        .set_crafting_cell((ctx.tag - PROCESS_CRAFT_CELL) as usize, held.as_ref())
            })
        } else if block == "storagenetwork:process_kabel"
            && (PROCESS_INPUT_SET..PROCESS_OUTPUT_SET + PROCESS_GHOSTS as u64).contains(&ctx.tag)
        {
            let output = ctx.tag >= PROCESS_OUTPUT_SET;
            let first = if output {
                PROCESS_OUTPUT_SET
            } else {
                PROCESS_INPUT_SET
            };
            let slot = (ctx.tag - first) as usize;
            filter::update(ctx.world, session.site, block, |policy| {
                if !policy.process.crafting_grid.is_empty()
                    || !process_can_reconfigure(api, ctx.world, session.site, &policy.process)
                {
                    return false;
                }
                let (layout, samples) = policy.samples_mut(output);
                if let Some(index) = layout.index(samples.len(), slot) {
                    if click.as_ref().is_some_and(|click| click.button == 1) {
                        return adjust_ghost(&mut samples[index], ctx.quick_move);
                    }
                    return layout.remove(samples, slot);
                }
                click
                    .as_ref()
                    .and_then(|click| click.cursor)
                    .and_then(stack::Stack::parse)
                    .and_then(|item| item.with_count(1))
                    .and_then(|bytes| stack::Stack::parse(&bytes))
                    .is_some_and(|ghost| layout.insert(samples, slot, ghost))
            })
        } else if ctx.tag == OP_SAMPLE {
            let Some(click) = click else { return };
            let sample = match click.cursor {
                Some(raw) => {
                    let Some(item) = stack::Stack::parse(raw) else {
                        return;
                    };
                    Some(item)
                }
                None => None,
            };
            filter::update(ctx.world, session.site, block, |policy| {
                policy.configure_operation(sample)
            })
        } else if matches!(
            ctx.tag,
            OP_COMPARE | OP_INCREASE | OP_DECREASE | OP_INCREASE_STACK
        ) {
            filter::update(ctx.world, session.site, block, |policy| {
                if !policy.has_upgrade(filter::Upgrade::Operation) {
                    return false;
                }
                let rule = &mut policy.operation;
                match ctx.tag {
                    OP_COMPARE => rule.comparison = rule.comparison.next(),
                    OP_INCREASE => rule.limit = rule.limit.saturating_add(1).min(i32::MAX as u32),
                    OP_DECREASE => rule.limit = rule.limit.saturating_sub(1),
                    OP_INCREASE_STACK => {
                        rule.limit = rule.limit.saturating_add(64).min(i32::MAX as u32)
                    }
                    _ => return false,
                }
                true
            })
        } else if ctx.tag == FILTER_CLEAR {
            filter::update(ctx.world, session.site, block, |policy| {
                if block == "storagenetwork:process_kabel"
                    && !process_can_reconfigure(api, ctx.world, session.site, &policy.process)
                {
                    return false;
                }
                if block == "storagenetwork:process_kabel"
                    && !policy.process.crafting_grid.is_empty()
                {
                    policy.process.crafting_grid.fill(None);
                    policy.process.crafting_cursor = 0;
                    return true;
                }
                if policy.patterns.is_empty() {
                    return false;
                }
                policy.patterns.clear();
                policy.filter_slots = Default::default();
                if block == "storagenetwork:process_kabel" {
                    policy.process.input_slots = Default::default();
                    policy.process.phase = filter::ProcessPhase::Exporting;
                    policy.process.index = 0;
                    policy.process.progress = 0;
                }
                true
            })
        } else if (UPGRADE_SLOT..=UPGRADE_INSERT).contains(&ctx.tag) {
            let Some(click) = click else { return };
            let slot = (ctx.tag != UPGRADE_INSERT).then_some((ctx.tag - UPGRADE_SLOT) as usize);
            filter_panel::transfer(api, &session, block, &click, slot)
        } else if (FILTER_SAMPLE..FILTER_SAMPLE + filter::MAX_FILTERS as u64).contains(&ctx.tag)
            && block != "storagenetwork:process_kabel"
        {
            let Some(click) = click else { return };
            let slot = (ctx.tag - FILTER_SAMPLE) as usize;
            filter::update(ctx.world, session.site, block, |policy| {
                let samples = &mut policy.patterns;
                let layout = &mut policy.filter_slots;
                if let Some(index) = layout.index(samples.len(), slot) {
                    if click.button == 1 {
                        return adjust_ghost(&mut samples[index], ctx.quick_move);
                    }
                    return layout.remove(samples, slot);
                }
                click
                    .cursor
                    .and_then(stack::Stack::parse)
                    .is_some_and(|item| item.count <= 64 && layout.insert(samples, slot, item))
            })
        } else {
            false
        };
        drop(_guard);
        if changed {
            comparator::mark_dimension(ctx.world);
            if block == "storagenetwork:drawer" {
                let _ = show_drawer(&ctx.player, ctx.world, session.site);
            } else {
                // The chest fallback changes the field through +/- controls. Reopen
                // it with the new initial input, including when crossing four digits.
                let refresh = (!matches!(ctx.tag, OP_INCREASE | OP_DECREASE | OP_INCREASE_STACK))
                    .then_some(ctx.inventory);
                let _ = show_filter(&ctx.player, ctx.world, session.site, block, refresh);
            }
        } else if block == "storagenetwork:process_kabel"
            && ctx.tag == PROCESS_QUEUE
            && filter::load(ctx.world, session.site, block)
                .is_some_and(|policy| !policy.process.crafting_grid.is_empty())
        {
            ctx.player.action_bar(
                "Attach a vanilla Crafter, set its input face, and configure a valid 3x3 recipe",
            );
        }
        return;
    }
    let Ok(_guard) = OPERATIONS.lock() else {
        return;
    };
    let identity = (session.incarnation, session.block_state);
    // Paging and sorting are also actions on the original network entry point.
    // A stale menu must not acquire authority over a replacement block by reopening it.
    if ctx.world.dimension_id() != Some(session.dimension.as_str())
        || session
            .remote
            .as_ref()
            .is_some_and(|item| !item.present(&ctx.player))
        || remote::identity(api, ctx.world, session.site, session.remote.as_ref()) != Some(identity)
    {
        return;
    }
    let keep_view =
        session.page.shape.is_some() || click.as_ref().is_some_and(|c| c.cursor.is_some());
    if ctx.tag == PREVIOUS || ctx.tag == NEXT {
        session.page.index = if ctx.tag == PREVIOUS {
            session.page.index.saturating_sub(1)
        } else {
            session.page.index.saturating_add(1)
        };
        let _ = show_catalogue(
            &ctx.player,
            ctx.world,
            session.site,
            session.page,
            session.remote,
            Some(identity),
            keep_view.then_some(ctx.inventory),
        );
        return;
    }
    if let Some(setting) = Setting::from_tag(ctx.tag) {
        if let Some(item) = &session.remote {
            let Some(updated) = item.change(&ctx.player, setting) else {
                return;
            };
            session.remote = Some(updated);
        } else if !setting.change_block(ctx.world, session.site, identity, Owner::Inventory) {
            return;
        }
        session.page.index = 0;
        let _ = show_catalogue(
            &ctx.player,
            ctx.world,
            session.site,
            session.page,
            session.remote,
            Some(identity),
            keep_view.then_some(ctx.inventory),
        );
        return;
    }
    let Some(click) = click else { return };
    let Some((net, _)) = remote::network(
        api,
        ctx.world,
        session.site,
        session.remote.as_ref(),
        Some(identity),
    ) else {
        return;
    };
    let Some((_, kind)) = craft::managed() else {
        return;
    };
    transfer_catalogue(
        api,
        &net,
        kind,
        &click,
        session.visible.get(ctx.tag as usize),
    );
    let _ = show_catalogue(
        &ctx.player,
        ctx.world,
        session.site,
        session.page,
        session.remote,
        Some(identity),
        Some(ctx.inventory),
    );
}

/// InsertMessage and RequestMessage use the same rules on every network screen.
fn transfer_catalogue(
    api: Runtime,
    net: &Network,
    kind: MenuKind,
    click: &GhostClick<'_>,
    expected: Option<&stack::Request>,
) {
    let store = live(api, click.world);
    let cursor = click.cursor.unwrap_or_default();
    let menu = (kind, click.inventory);
    let from_player = click.player_slot.is_some();
    let into_inventory = click.kind == GhostClickKind::QuickMove;
    let moved = if from_player || (!into_inventory && !cursor.is_empty()) {
        if click.button == inventory_menu::CATALOGUE_SINGLE {
            return;
        }
        let source = if from_player {
            click.stack
        } else {
            click.cursor
        };
        let Some(item) = source.and_then(stack::Stack::parse) else {
            return;
        };
        let limit = if !from_player && click.button == 1 {
            1
        } else {
            item.count
        };
        inventory::deposit(&store, net, &item, limit, |world, credit, _, before| {
            let Some(source) = item.with_count(before) else {
                return false;
            };
            let (cursor, player_slot) = match click.player_slot {
                Some(slot) => {
                    let Ok(slot) = u8::try_from(slot) else {
                        return false;
                    };
                    (cursor, Some((slot, source.as_slice())))
                }
                None => (source.as_slice(), None),
            };
            match credit {
                inventory::Credit::Native(credit) => api.linked.deposit.deposit(
                    world,
                    &click.player,
                    menu,
                    credit,
                    cursor,
                    player_slot,
                ),
                inventory::Credit::Cradle(edit) => {
                    let Ok(count) = u8::try_from(edit.moved) else {
                        return false;
                    };
                    let view = containers::CatalogueView {
                        player: &click.player,
                        menu,
                        cursor,
                    };
                    api.linked
                        .content
                        .deposit(world, view, edit.participant(), count, player_slot)
                }
            }
        })
    } else {
        let Some(expected) = expected else { return };
        if !click
            .stack
            .and_then(stack::Stack::parse)
            .is_some_and(|stack| stack.same_item(&expected.sample))
        {
            return;
        }
        let max = max_stack(api, &expected.sample);
        let requested = match click.button {
            inventory_menu::CATALOGUE_SINGLE => RequestAmount::One,
            1 => RequestAmount::Half,
            _ => RequestAmount::Stack,
        };
        let delivered = inventory::withdraw(
            &store,
            net,
            &expected.sample,
            requested,
            max,
            inventory::Delivery {
                transfer: api.linked,
                player: click.player,
                menu,
                cursor,
                into_inventory,
            },
        );
        if delivered == 0 {
            click
                .player
                .action_bar("Requested item is no longer available");
        }
        delivered
    };
    if moved > 0 {
        comparator::mark_root(&net.root);
    }
}

fn is_entry_point(api: Runtime, world: World<'_>, site: Pos, remote: bool) -> bool {
    let mut state = [content::UNLOADED_STATE];
    world.read(&[site], &mut state)
        && if remote {
            blocks::node(api.content, state[0]).is_some_and(|node| node.role == Role::Root)
        } else {
            blocks::is_request(api.content, state[0])
        }
}

/// Hopper/dropper push path. The SDK offers one saved item at a time, and simulation must
/// never mutate storage. A physically adjacent offering hopper is excluded as a destination
/// to avoid recursive transfers through its own IItemHandler capability.
fn receive_hopper(offer: Offer<'_>) -> u32 {
    let Some(api) = RUNTIME.get().copied() else {
        return 0;
    };
    let Some(original) = stack::Stack::parse(offer.stack) else {
        return 0;
    };
    if original.count != 1 {
        return 0;
    }
    let Some((definition, _)) = blocks::kind(api.content, offer.state) else {
        return 0;
    };
    if !(matches!(
        definition.role,
        Role::Root | Role::Request | Role::Collector
    ) || definition.id == exchange::ID)
        || !is_current_block(api, offer.world, offer.position, definition.id)
    {
        return 0;
    }
    if definition.role == Role::Collector
        && !filter::load(offer.world, offer.position, definition.id).is_some_and(|policy| {
            policy.enabled(offer.world.has_neighbor_signal(offer.position))
                && policy.allows(&original)
        })
    {
        return 0;
    }
    let Ok(_guard) = OPERATIONS.try_lock() else {
        return 0;
    };
    let Ok(net) = graph(api, offer.world, offer.position) else {
        return 0;
    };
    let exclude = topology::neighbor(offer.position, offer.face);
    let Some(remainder) = inventory::insert_links_except(
        &live(api, offer.world),
        &net,
        offer.stack,
        offer.simulate,
        exclude,
    ) else {
        return 0;
    };
    if remainder.is_empty() {
        if !offer.simulate {
            comparator::mark_root(&net.root);
        }
        return 1;
    }
    if !stack::Stack::parse(&remainder)
        .is_some_and(|rest| rest.same_item(&original) && rest.count == 1)
    {
        moddedmc_api::error("storagenetwork: invalid remainder from hopper deposit");
    }
    0
}

fn reconsider_cable_rate(
    world: World<'_>,
    pos: Pos,
    block: &str,
    before: &filter::Filter,
    after: &filter::Filter,
) {
    if !matches!(
        block,
        "storagenetwork:import_kabel"
            | "storagenetwork:import_filter_kabel"
            | "storagenetwork:export_kabel"
    ) {
        return;
    }
    let interval = settings::active().io_ticks;
    if before.interval(interval) != after.interval(interval)
        && let Some(dimension) = world.dimension_id()
        && let Ok(mut all) = SITES.lock()
        && let Some(entry) = all.get_mut(dimension).and_then(|ports| ports.get_mut(&pos))
    {
        entry.reconsider();
    }
}

fn is_vanilla_crafter(api: Runtime, world: World<'_>, position: Pos) -> Option<bool> {
    let mut state = [content::UNLOADED_STATE];
    if !world.read(&[position], &mut state) || state[0] == content::UNLOADED_STATE {
        return None;
    }
    api.content.describe_state(state[0]).map(|selector| {
        selector == "minecraft:crafter" || selector.starts_with("minecraft:crafter[")
    })
}

fn process_target(api: Runtime, world: World<'_>, site: Pos) -> Option<Pos> {
    let mut state = [content::UNLOADED_STATE];
    if !world.read(&[site], &mut state) || state[0] == content::UNLOADED_STATE {
        return None;
    }
    let node = blocks::node(api.content, state[0])?;
    neighbor(site, node.face)
}

fn has_crafter_inventory(api: Runtime, world: World<'_>, target: Pos, face: u8) -> bool {
    api.containers
        .at(world, target, face)
        .is_some_and(|container| container.slots() == Some(9))
}

/// A stale/missing in-flight flag must not let a menu overwrite a Crafter grid
/// that already contains ingredients. Read all accessible faces before
/// allowing recipe edits; an unavailable Crafter inventory fails closed.
fn crafter_grid_is_empty(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    process: &filter::ProcessPlan,
) -> bool {
    if process.crafting_grid.is_empty() {
        return true;
    }
    let Some(target) = process_target(api, world, site) else {
        return false;
    };
    match is_vanilla_crafter(api, world, target) {
        Some(false) => return true,
        Some(true) => {}
        None => return false,
    }
    for face in 0..6 {
        let Some(container) = api.containers.at(world, target, face) else {
            continue;
        };
        if container.slots() != Some(9) {
            continue;
        }
        return (0..9).all(|slot| container.stack(slot).is_none());
    }
    false
}

fn process_can_reconfigure(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    process: &filter::ProcessPlan,
) -> bool {
    process.can_reconfigure() && crafter_grid_is_empty(api, world, site, process)
}

/// ScreenCableProcess.handleGridClick changes the ghost, never the carried stack.
fn adjust_ghost(ghost: &mut stack::Stack, decrease: bool) -> bool {
    let next = if decrease {
        ghost.count.saturating_sub(1).max(1)
    } else {
        (ghost.count + 1).min(64)
    };
    if next == ghost.count {
        return false;
    }
    let Some(raised) = ghost
        .with_count(next)
        .and_then(|bytes| stack::Stack::parse(&bytes))
    else {
        return false;
    };
    *ghost = raised;
    true
}

/// `TileCableProcess.importFilters`: one-count ghosts of the machine's non-empty slots on a
/// face, at most nine. None when that face exposes no inventory.
fn machine_ghosts(
    api: Runtime,
    world: World<'_>,
    target: Pos,
    face: u8,
) -> Option<Vec<stack::Stack>> {
    let container = api.containers.at(world, target, face)?;
    let mut ghosts: Vec<stack::Stack> = Vec::new();
    for slot in 0..container.slots()?.min(inventory::MAX_SLOTS as u32) {
        if ghosts.len() >= PROCESS_GHOSTS {
            break;
        }
        let Some(ghost) = container
            .stack(slot)
            .and_then(|bytes| stack::Stack::parse(&bytes))
            .and_then(|item| item.with_count(1))
            .and_then(|bytes| stack::Stack::parse(&bytes))
        else {
            continue;
        };
        ghosts.push(ghost);
    }
    Some(ghosts)
}

/// The host's ordered load/unload content events form the live automation index. Save files
/// contain only placed blocks; the index is reconstructed after restart through load events.
fn tick(world: World<'_>, tick: u64, events: &[ContentEvent]) {
    let Some(api) = RUNTIME.get().copied() else {
        return;
    };
    cable::refresh(api, world, events);
    cradle::tick(api, world, events);
    let world_clock = world.game_time();
    let refresh_links = settings::chunk_refresh_due(world_clock, tick);
    receiver::tick(api, world, refresh_links, events);
    drawer_front::tick(api, world, tick, events);
    holder_menu::tick(api, world);
    craft::tick(world);
    comparator::tick(api, world, tick, events);
    chunkload::tick(api, world, refresh_links, events);
    if events.is_empty() && !HAS_SITES.load(Ordering::Acquire) {
        return;
    }
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let positions = {
        let Ok(mut guard) = SITES.lock() else { return };
        let current = if let Some(existing) = guard.get_mut(dimension) {
            existing
        } else if events.is_empty() {
            return;
        } else {
            guard.entry(dimension.into()).or_default()
        };
        for event in events {
            if event.reason != content::UNLOADED
                && event.reason != content::MOVED_STATE_CHANGED
                && blocks::node(api.content, event.state)
                    .is_some_and(|n| matches!(n.role, Role::Import | Role::Export | Role::Process))
            {
                // A connection or water state update is not a new automation
                // cable. Keep its scheduled deadline instead of resetting it.
                if matches!(
                    event.reason,
                    content::STATE_CHANGED | content::NEIGHBOR_CHANGED
                ) && blocks::kind(api.content, event.previous)
                    .zip(blocks::kind(api.content, event.state))
                    .is_some_and(|((old, _), (new, _))| old.id == new.id)
                {
                    current
                        .entry(event.position)
                        .or_insert_with(|| scheduler::Cable::new(tick));
                } else {
                    current.insert(event.position, scheduler::Cable::new(tick));
                }
            } else {
                current.remove(&event.position);
            }
        }
        let positions = scheduler::candidates(current, tick);
        if !events.is_empty() {
            HAS_SITES.store(
                guard.values().any(|positions| !positions.is_empty()),
                Ordering::Release,
            );
        }
        positions
    };
    if positions.is_empty() {
        return;
    }
    let Ok(_guard) = OPERATIONS.try_lock() else {
        return;
    };
    let mut states = vec![content::UNLOADED_STATE; positions.len()];
    if !world.read(&positions, &mut states) {
        return;
    }
    // Reuse the graph snapshot for every due port in the same cable component. One large
    // storage network with 128 ports costs one graph walk instead of 128 full world scans.
    let mut networks: Vec<Network> = Vec::new();
    for (site, state) in positions.into_iter().zip(states) {
        if state == content::UNLOADED_STATE {
            continue;
        }
        let Some((definition, _)) = blocks::kind(api.content, state) else {
            continue;
        };
        let Some((policy, snapshot)) = filter::load_snapshot(world, site, definition.id) else {
            continue;
        };
        if snapshot.state != state || !policy.enabled(world.has_neighbor_signal(site)) {
            continue;
        }
        let should_run = {
            let Ok(mut guard) = SITES.lock() else {
                continue;
            };
            let Some(next) = guard
                .get_mut(dimension)
                .and_then(|ports| ports.get_mut(&site))
            else {
                continue;
            };
            let (base_ticks, phase) = match definition.role {
                Role::Import | Role::Export => (
                    settings::active().io_ticks,
                    Some(world_clock.unwrap_or_else(|| i64::try_from(tick).unwrap_or(i64::MAX))),
                ),
                _ => (settings::DEFAULT_IO_TICKS, None),
            };
            next.take(tick, phase, policy.interval(base_ticks))
        };
        if !should_run {
            continue;
        }
        let graph_index = if let Some(index) = networks
            .iter()
            .position(|net| net.local.nodes.contains_key(&site))
        {
            index
        } else {
            let Ok(net) = graph(api, world, site) else {
                continue;
            };
            networks.push(net);
            networks.len() - 1
        };
        let net = &networks[graph_index];
        let Some(port) = net
            .local
            .endpoints
            .iter()
            .copied()
            .find(|e| e.cable == site)
        else {
            continue;
        };
        let store = live(api, world);
        // A source debit can itself cross the operation threshold. Finish the
        // journaled delivery before testing whether to start another transfer.
        if policy.process.escrow.is_none() && !inventory::operation_allows(&store, net, &policy) {
            continue;
        }
        if port.role == Role::Process {
            if !policy.process.crafting_grid.is_empty() {
                if is_vanilla_crafter(api, world, port.target) != Some(true) {
                    continue;
                }
                let step = process::feed_crafter(&store, net, port, &policy, api.crafting, world);
                if step.moved > 0 {
                    comparator::mark_root(&net.root);
                }
                if step.finished || step.loaded.is_some() {
                    let changed = filter::update(world, site, definition.id, |current| {
                        if !current.process.same_crafting_config(&policy.process)
                            || current.process.pending != policy.process.pending
                            || current.process.crafting_loaded != policy.process.crafting_loaded
                        {
                            return false;
                        }
                        if step.finished {
                            if !current.process.crafting_loaded {
                                return false;
                            }
                            current.process.crafting_loaded = false;
                            current.process.pending = current.process.pending.saturating_sub(1);
                            true
                        } else if let Some(loaded) = step.loaded {
                            if current.process.crafting_loaded == loaded {
                                return false;
                            }
                            current.process.crafting_loaded = loaded;
                            true
                        } else {
                            false
                        }
                    });
                    if !changed && (step.moved > 0 || step.finished) {
                        moddedmc_api::error(
                            "storagenetwork: Crafter grid moved but its in-flight marker did not commit",
                        );
                    }
                }
                continue;
            }
            let moved = process::step(&store, net, port, &policy);
            if moved > 0 {
                comparator::mark_root(&net.root);
            }
            continue;
        }
        if port.role == Role::Import {
            if inventory::import_one(&store, net, port, &policy, &snapshot) {
                comparator::mark_root(&net.root);
            }
            continue;
        }
        if inventory::export_one(&store, net, port, &policy) {
            comparator::mark_root(&net.root);
        }
    }
}

moddedmc_api::export_mod!(StorageNetwork);
