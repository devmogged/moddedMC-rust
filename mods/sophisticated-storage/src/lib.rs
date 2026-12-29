mod alchemy;
mod auto_cooking;
mod automation;
mod barrel_material;
mod barrel_material_brush;
mod barrel_visual;
mod blocks;
mod compacting;
mod compression;
mod compression_ledger;
mod connectors;
mod consumable;
mod controller;
mod cooking;
mod decoration;
mod decoration_parts;
mod double_chests;
mod dye_crafting;
mod feeding;
mod filter_menu;
mod filters;
mod general_config;
mod group_packing;
mod hopper_menu;
mod hopper_upgrades;
mod infinity;
mod inventory;
mod jukebox;
mod limited;
mod limited_config;
mod limited_visual;
mod linked_storage;
#[path = "../../../shared/sophisticated-linker-presentation.rs"]
mod linker_presentation;
mod links;
mod lock_visual;
mod locking;
mod magnets;
mod memory;
mod names;
mod ordinary_display;
mod packing;
mod pages;
mod paintbrush;
mod release_block_components;
mod release_block_defaults;
mod release_catalog;
mod release_comparators;
mod release_conditions;
mod release_finishers;
mod release_item_conditions;
mod release_machine_owners;
mod release_placement;
mod release_scalar_components;
mod release_settings;
mod release_startup_id_lists;
mod release_tool_properties;
mod shulkers;
mod sort_order;
mod stack_upgrades;
mod storage_io;
mod storage_tool;
mod tanks;
mod tape_visual;
mod templates;
mod tier_visual;
mod tiers;
mod upgrade_limits;
mod upgrade_menu;
mod upgrade_slots;
mod upgrade_visual;
mod voiding;
mod wash_paint;
#[path = "../../../shared/sophisticated-water-wash.rs"]
mod water_wash;
mod wood;
mod workstation;
mod xp_pump;

fn resource_id(id: &str) -> bool {
    let Some((namespace, path)) = id.split_once(':') else {
        return false;
    };
    let ordinary = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_.-".contains(&c);
    !namespace.is_empty()
        && !path.is_empty()
        && namespace.bytes().all(ordinary)
        && path.bytes().all(|c| ordinary(c) || c == b'/')
}

use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Mod, Player, Pos, RegistrationError, Registry,
    content::{self, Content, ContentEvent, World, WorldExtension},
    entities::{self, EntitiesExtension},
    interaction::{self, BlockUseResult, Interaction, InteractionExtension, UseBlock},
    inventory_menu::{self, Access, Managed, ManagedChange, ManagedSlots, MenuKind, Validity},
    stacks::{self, ItemStacks},
};

use blocks::{Family, storage};
use double_chests::Container;
use inventory::{Inventory, stack_limit};

const STORAGE_ACCESS: Access = Access {
    take: true,
    insert: true,
};
const BLOCK_REACH_SQUARED: f64 = 64.0;

struct Interfaces {
    content: Content,
    interaction: Interaction,
    menus: Managed,
    routes: inventory_menu::RouteFilters,
    stacks: ItemStacks,
}

static API: OnceLock<Interfaces> = OnceLock::new();
static MENU: OnceLock<MenuKind> = OnceLock::new();

struct SophisticatedStorage;

impl Mod for SophisticatedStorage {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        release_conditions::start()?;
        general_config::configure();
        compression::configure();
        limited_config::configure();
        upgrade_slots::configure();
        tanks::configure();
        upgrade_limits::configure();
        stack_upgrades::configure();
        shulkers::configure();
        filters::configure();
        compacting::configure();
        voiding::configure();
        let content = content::require()?;
        moddedmc_api::block_physics::require()?.require_state_predicates()?;
        content.require_block_material()?;
        content.require_dynamic_comparator_output()?;
        content.require_replaced()?;
        content.require_neighbor_shape()?;
        moddedmc_api::multi_entity_cas::require()?;
        moddedmc_api::multi_entity_cas::require_player_replacement()?;
        content.require_extension(WorldExtension::BlockEntities)?;
        content.require_extension(WorldExtension::ContentEntityTransaction)?;
        content.require_extension(WorldExtension::FluidId)?;
        content.require_extension(WorldExtension::ChestObstruction)?;
        let interaction = interaction::require()?;
        interaction.require_extension(InteractionExtension::BlockUse)?;
        interaction.require_extension(InteractionExtension::HandBlockStateTransaction)?;
        content.require_extension(WorldExtension::ContentEntityReplacement)?;
        moddedmc_api::items::require_block_defaults()?;
        shulkers::require(content, interaction)?;
        packing::require(interaction)?;
        group_packing::require()?;
        linked_storage::require()?;
        moddedmc_api::text_localization::require()?;
        interaction.require_extension(InteractionExtension::BlockItemPlaced)?;
        moddedmc_api::block_displays::require()?;
        let stacks = stacks::require()?;
        stacks.require_portable_block_entity()?;
        entities::require()?.require_extension(EntitiesExtension::Player)?;
        inventory_menu::require_durable_checkpoint()?;
        let menus = inventory_menu::require_managed()?;
        let routes = inventory_menu::require_route_filters()?;
        menus.require_open_view()?;
        menus.require_limits()?;
        menus.require_capacity()?;
        menus.require_conversion()?;
        menus.require_recovery()?;
        automation::require()?;
        compacting::require()?;
        limited::require(content, interaction)?;
        hopper_upgrades::require(content)?;
        magnets::require()?;
        feeding::require()?;
        cooking::require()?;
        jukebox::require()?;
        workstation::require()?;
        decoration::require()?;
        limited_visual::require()?;
        tier_visual::require()?;
        pages::require()?;
        templates::require()?;
        controller::require(content)?;
        links::require(interaction)?;
        storage_tool::require()?;
        interaction.require_extension(InteractionExtension::PreUseRay)?;
        tanks::require()?;
        xp_pump::require()?;
        let _ = API.set(Interfaces {
            content,
            interaction,
            menus,
            routes,
            stacks,
        });
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let api = API.get().ok_or(RegistrationError::InvalidDefinition)?;
        blocks::register(api.content, registry)?;
        controller::register(api.content, registry)?;
        connectors::register(api.content, registry)?;
        tanks::register(api.content, registry)?;
        tanks::held::register(registry)?;
        storage_io::register(api.content, registry)?;
        links::register(api.content, api.interaction, registry)?;
        storage_tool::register(registry)?;
        shulkers::register(api.content, api.interaction, registry)?;
        release_catalog::register(api.content, registry)?;
        dye_crafting::register(registry)?;
        packing::register(registry)?;
        group_packing::register(registry)?;
        linked_storage::register(registry)?;
        tiers::register(registry)?;
        stack_upgrades::register(registry)?;
        filters::register(registry)?;
        workstation::register(registry)?;
        api.interaction.on_block_item_placed(registry, |event| {
            names::placed(event);
            wood::placed(event);
            double_chests::placed(event);
            linked_storage::placed(event);
            storage_tool::placed(event);
            tanks::placed(event);
            decoration::placed(event);
            barrel_material::placed(event);
            barrel_visual::refresh(event.world, event.position);
            barrel_material_brush::placed_holder(event);
            controller::automatic::placed(event.world, event.position);
        })?;
        api.content
            .on_neighbor_shape(registry, double_chests::update_shape)?;
        let blocks: Vec<_> = blocks::STORAGE.iter().map(|storage| storage.id).collect();
        let comparator_blocks: Vec<_> = blocks.iter().copied().chain(tanks::ids()).collect();
        api.content
            .on_comparator_output(registry, &comparator_blocks, comparator)?;
        api.content.on_replaced(registry, drop_contents)?;
        api.content.on_tick_with_external_nbt(registry, tick)?;
        automation::register(registry, &blocks)?;
        magnets::register(registry)?;
        api.interaction.on_use_block(registry, use_storage)?;
        api.interaction.on_block_attack_start(registry, |event| {
            if limited::attack(event) {
                return true;
            }
            packing::warn_on_attack(event);
            false
        })?;
        api.interaction
            .on_player_block_permission(registry, packing::allow_break)?;
        api.routes.register(upgrade_limits::destinations)?;
        templates::register(registry)?;
        let menu = api.menus.register(
            registry,
            change_inventory,
            pages::action,
            valid_menu,
            |context, slot, stack| {
                if infinity::is_context(context) {
                    return false;
                }
                decoration::accepts(context, slot, stack)
                    .or_else(|| workstation::accepts(context, slot, stack))
                    .or_else(|| upgrade_menu::accepts(context, slot, stack))
                    .unwrap_or_else(|| shulkers::allows_menu(context, slot, stack))
            },
            |context, stack| {
                if infinity::is_context(context) {
                    return 0;
                }
                decoration::routes(context, stack)
                    .or_else(|| workstation::route(context))
                    .or_else(|| upgrade_menu::route(context, stack))
                    .or_else(|| {
                        let view = View::decode(context)?;
                        (!view.is_tank()).then_some(())?;
                        compression::routes(view, &inventory::decode_stack(stack)?)
                    })
                    .unwrap_or((1 << pages::MAX_MENU_SLOTS) - 1)
            },
        )?;
        memory::bind_slots()?;
        MENU.set(menu).map_err(|_| RegistrationError::DuplicateId)
    }
}

fn reconcile_upgrade_events(world: World<'_>, events: &[ContentEvent]) {
    for event in events {
        if storage(event.state).is_none() && storage(event.previous).is_none() {
            continue;
        }
        match event.reason {
            content::UNLOADED => {
                hopper_upgrades::remove(world, event.position);
                magnets::unload(world, event.position);
                feeding::unload(world, event.position);
                alchemy::unload(world, event.position);
                cooking::unload(world, event.position);
            }
            content::LOADED
            | content::STATE_CHANGED
            | content::MOVED_STATE_CHANGED
            | content::EXTERNAL_NBT_CHANGED => {
                let container = Container::load(world, event.position);
                let data = container
                    .as_ref()
                    .and_then(|c| fastnbt::from_bytes::<inventory::Compound>(c.data()).ok());
                let slots = container.as_ref().zip(data.as_ref()).and_then(|(c, data)| {
                    stack_upgrades::read_slots(data, upgrade_slots::count(c.storage, data))
                });
                hopper_upgrades::reconcile_loaded(
                    world,
                    event.position,
                    container.as_ref(),
                    slots.as_deref(),
                );
                magnets::reconcile_loaded(world, event.position, container.as_ref(), data.as_ref());
                feeding::reconcile_loaded(
                    world,
                    event.position,
                    container.as_ref(),
                    slots.as_deref(),
                );
                alchemy::reconcile_loaded(
                    world,
                    event.position,
                    container.as_ref(),
                    slots.as_deref(),
                );
                cooking::reconcile_loaded(
                    world,
                    event.position,
                    container.as_ref(),
                    slots.as_deref(),
                );
            }
            _ => {}
        }
    }
}

fn tick(world: World<'_>, time: u64, events: &[ContentEvent]) {
    controller::automatic::tick(world, events);
    linked_storage::tick(world);
    upgrade_slots::tick(world, events);
    if time.is_multiple_of(20) {
        filter_menu::prune(world);
        infinity::prune(world);
    }
    reconcile_upgrade_events(world, events);
    hopper_upgrades::tick_scheduled(world, time);
    magnets::tick_scheduled(world, time, events);
    feeding::tick_scheduled(world, time);
    alchemy::tick_scheduled(world, time);
    cooking::tick_scheduled(world, time);
    jukebox::tick(world);
    upgrade_menu::tick(world, time);
    workstation::tick(world, time);
    pages::tick(world, time, events);
    templates::tick(world);
    decoration::tick(world, time);
    tape_visual::tick(world, events);
    limited_visual::tick(world, events);
    ordinary_display::tick(world, time, events);
    lock_visual::tick(world, events);
    upgrade_visual::tick(world, events);
    tier_visual::tick(world, events);
    barrel_visual::tick(world, events);
    tanks::tick(world, time, events);
    xp_pump::tick(world, time, events);
    compacting::tick(world);
    for event in events {
        if event.reason != content::UNLOADED {
            shulkers::restore_color(world, event);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct View {
    position: Pos,
    incarnation: u64,
    partner: u64,
    page: u8,
    kind: upgrade_limits::Kind,
    base_limit: u32,
    upgrade_start: u8,
    upgrade_slots: u8,
    primary_slots: u16,
    secondary_slots: u8,
    compression: bool,
    compression_mask: u64,
}

impl View {
    const CONTEXT_LEN: usize = 48;

    fn encode(self) -> [u8; Self::CONTEXT_LEN] {
        let mut context = [0; Self::CONTEXT_LEN];
        context[..4].copy_from_slice(&self.position.x.to_le_bytes());
        context[4..8].copy_from_slice(&self.position.y.to_le_bytes());
        context[8..12].copy_from_slice(&self.position.z.to_le_bytes());
        context[12..20].copy_from_slice(&self.incarnation.to_le_bytes());
        context[20] = self.page;
        context[21] = self.kind as u8;
        context[22..26].copy_from_slice(&self.base_limit.to_le_bytes());
        context[26..34].copy_from_slice(&self.partner.to_le_bytes());
        context[34] = self.upgrade_start;
        context[35] = self.upgrade_slots;
        let [low, high] = self.primary_slots.to_le_bytes();
        context[36] = low;
        context[37] = self.secondary_slots;
        context[40..48].copy_from_slice(&self.compression_mask.to_le_bytes());
        context[38] = u8::from(self.compression);
        context[39] = high;
        context
    }

    fn decode(context: &[u8]) -> Option<Self> {
        if context.len() != Self::CONTEXT_LEN {
            return None;
        }
        Some(Self {
            position: Pos {
                x: i32::from_le_bytes(context.get(..4)?.try_into().ok()?),
                y: i32::from_le_bytes(context.get(4..8)?.try_into().ok()?),
                z: i32::from_le_bytes(context.get(8..12)?.try_into().ok()?),
            },
            incarnation: u64::from_le_bytes(context.get(12..20)?.try_into().ok()?),
            page: *context.get(20)?,
            kind: upgrade_limits::Kind::decode(context[21])?,
            base_limit: u32::from_le_bytes(context.get(22..26)?.try_into().ok()?),
            partner: u64::from_le_bytes(context.get(26..34)?.try_into().ok()?),
            upgrade_start: *context.get(34)?,
            upgrade_slots: *context.get(35)?,
            primary_slots: u16::from_le_bytes([context[36], context[39]]),
            secondary_slots: *context.get(37)?,
            compression_mask: u64::from_le_bytes(context[40..48].try_into().ok()?),
            compression: match context[38] {
                0 => false,
                1 => true,
                _ => return None,
            },
        })
    }

    fn is_tank(self) -> bool {
        self.kind == upgrade_limits::Kind::Tank
    }

    fn menu_id(self) -> u64 {
        if self.is_tank() {
            return self.incarnation * pages::ID_STRIDE + pages::TANK_PAGE;
        }
        // Result controls are deferred. A split or a newly placed opposite
        // half must not reuse the old paired partition's immutable menu.
        let incarnation = if self.compression {
            self.incarnation.max(self.partner)
        } else {
            self.incarnation
        };
        incarnation * pages::ID_STRIDE
            + u64::from(self.page)
            + if self.compression {
                pages::COMPRESSION_OFFSET
            } else {
                0
            }
            + if self.partner == 0 {
                0
            } else {
                pages::PAIR_PAGE_OFFSET
            }
    }

    fn switches_compression(self, old: Self) -> bool {
        (self.compression != old.compression
            || self.compression
                && (self.compression_mask != old.compression_mask
                    || self.base_limit != old.base_limit))
            && Self {
                compression: old.compression,
                compression_mask: old.compression_mask,
                base_limit: old.base_limit,
                ..self
            } == old
    }

    fn upgrade_range(self) -> std::ops::Range<usize> {
        let start = usize::from(self.upgrade_start);
        start..start + usize::from(self.upgrade_slots)
    }

    fn access(self, page: pages::Page) -> Vec<Access> {
        let mut access = page.access();
        if self.compression {
            for (i, access) in access[..page.item_count()].iter_mut().enumerate() {
                if self.compression_mask & (1 << i) != 0 {
                    *access = Access {
                        take: false,
                        insert: false,
                    };
                }
            }
        }
        access[self.upgrade_range()].fill(STORAGE_ACCESS);
        access
    }

    fn menu_stacks(
        self,
        world: Option<World<'_>>,
        page: pages::Page,
        inventory: &Inventory,
    ) -> Option<Vec<Option<Vec<u8>>>> {
        let mut stacks = page.stacks(inventory)?;
        if self.compression {
            page.set_compression_controls(&mut stacks)?;
        }
        if self.compression
            && let Some(world) = world
        {
            let quoted =
                compression::projection(world, inventory, self.base_limit, page.range(), true)?;
            stacks.get_mut(..quoted.len())?.clone_from_slice(&quoted);
        }
        if self.upgrade_slots != 0 {
            stack_upgrades::menu_stacks(
                inventory.entity_data(),
                stacks.get_mut(self.upgrade_range())?,
            )?;
        }
        Some(stacks)
    }

    fn limits(self, page: pages::Page) -> Vec<u32> {
        let mut limits = page.limits(self.base_limit);
        limits[self.upgrade_range()].fill(1);
        if self.compression {
            for (i, limit) in limits[..page.item_count()].iter_mut().enumerate() {
                if self.compression_mask & (1 << i) != 0 {
                    *limit = 0;
                }
            }
        }
        limits
    }

    fn reachable(self, player: &Player<'_>) -> bool {
        within_storage_reach(player, self.position)
    }
}

fn within_storage_reach(player: &Player<'_>, position: Pos) -> bool {
    let p = player.position();
    let dx = p.x - f64::from(position.x) - 0.5;
    let dy = p.y - f64::from(position.y) - 0.5;
    let dz = p.z - f64::from(position.z) - 0.5;
    dx * dx + dy * dy + dz * dz <= BLOCK_REACH_SQUARED
}

fn use_storage(event: &mut UseBlock<'_>) -> BlockUseResult {
    let Some(storage) = storage(event.state) else {
        return barrel_material_brush::use_holder(event)
            .or_else(|| decoration::use_block(event))
            .or_else(|| tanks::use_block(event))
            .unwrap_or_else(|| controller::use_block(event));
    };
    let Some(snapshot) = event.world.entity_snapshot(event.position) else {
        return if event.main_hand || storage.is_limited() {
            BlockUseResult::Fail
        } else {
            BlockUseResult::Pass
        };
    };
    if let Some(result) = infinity::use_storage(event, storage, &snapshot) {
        return result;
    }
    if packing::is_packed_bytes(&snapshot.nbt) {
        if event.with_item
            && event
                .stack
                .read()
                .and_then(|raw| inventory::decode_stack(&raw))
                .is_some_and(|stack| tiers::target(storage, &stack).is_some())
        {
            tiers::feedback(event, "Unpack the storage before upgrading its tier");
            return BlockUseResult::Fail;
        }
        return if event.with_item && (event.main_hand || storage.is_limited()) {
            BlockUseResult::Fail
        } else {
            BlockUseResult::Pass
        };
    }
    let linked = linked_storage::has_marker(&snapshot.nbt);
    if let Some(result) = linked_storage::use_tool(event, &snapshot, linked) {
        return result;
    }
    if linked {
        // A remote inventory does not remove the real lid at this endpoint.
        if storage.family == Family::Shulker
            && shulkers::can_open(event.world, event.position, event.state) != Some(true)
        {
            return if event.with_item {
                BlockUseResult::Fail
            } else {
                BlockUseResult::Pass
            };
        }
        if storage.is_limited()
            && let Some(result) = linked_storage::use_front(event, &snapshot, storage)
        {
            return result;
        }
        if event.with_item {
            return BlockUseResult::TryEmptyHand;
        }
        let open = || {
            let player = event.player?.as_player()?;
            let container = Container::load(event.world, event.position)?;
            if container.blocked(event.world) {
                return None;
            }
            Some(open_view(
                event.world,
                &player,
                container.page(0)?,
                &container,
            ))
        };
        return if open().unwrap_or(false) {
            BlockUseResult::Consume
        } else {
            BlockUseResult::Fail
        };
    }
    if let Some(result) = packing::pack_chest(event, storage, &snapshot) {
        return result;
    }
    if let Some(result) = compression::install(event, storage, &snapshot) {
        upgrade_visual::refresh(event.world, event.position);
        return result;
    }
    let pair = (storage.family == Family::Chest && double_chests::is_double(snapshot.state))
        .then(|| Container::from_snapshot(event.world, event.position, snapshot.clone()))
        .flatten();
    let primary = pair.as_ref().map_or(&snapshot, |c| &c.snapshot);
    if compression::blocks_fallback(&primary.nbt) {
        if event.with_item {
            if let Some(result) = tiers::apply(event, storage, &snapshot) {
                return result;
            }
            // Crouching with a matching chest is the ordinary side-placement
            // gesture, not a request to open this partition empty-handed.
            if event.sneaking
                && storage.family == Family::Chest
                && event.stack.read().is_some_and(|held| {
                    inventory::decode_stack(&held)
                        .is_some_and(|stack| filters::item_id(&stack) == Some(storage.id))
                })
            {
                return BlockUseResult::Pass;
            }
            return BlockUseResult::TryEmptyHand;
        }
        let open = || {
            let player = event.player?.as_player()?;
            let container = pair.or_else(|| {
                Container::from_snapshot(event.world, event.position, snapshot.clone())
            })?;
            if snapshot.state != event.state || container.lid_blocked(event.world) {
                return None;
            }
            Some(open_view(
                event.world,
                &player,
                container.page(0)?,
                &container,
            ))
        };
        return if open().unwrap_or(false) {
            BlockUseResult::Consume
        } else {
            BlockUseResult::Fail
        };
    }
    if let Some(result) = paintbrush::apply(event, &snapshot) {
        return result;
    }
    if !event.main_hand && !storage.is_limited() {
        return BlockUseResult::Pass;
    }
    if storage.family != Family::Chest
        && let Some(result) = packing::pack(event, storage, &snapshot)
    {
        upgrade_visual::refresh(event.world, event.position);
        return result;
    }
    if let Some(result) = tiers::apply(event, storage, &snapshot) {
        upgrade_visual::refresh(event.world, event.position);
        return result;
    }
    if let Some(result) = stack_upgrades::apply(event, storage, &snapshot) {
        upgrade_visual::refresh(event.world, event.position);
        return result;
    }
    if storage.is_limited()
        && let Some(result) = limited::deposit(event, storage, &snapshot)
    {
        return result;
    }
    if storage.is_limited() && !event.main_hand || event.sneaking && event.with_item {
        return BlockUseResult::Pass;
    }
    if storage.family == Family::Shulker
        && shulkers::can_open(event.world, event.position, event.state) != Some(true)
    {
        return if event.with_item {
            BlockUseResult::Fail
        } else {
            BlockUseResult::Pass
        };
    }
    if event.with_item {
        return BlockUseResult::TryEmptyHand;
    }

    let Some(container) =
        pair.or_else(|| Container::from_snapshot(event.world, event.position, snapshot.clone()))
    else {
        return BlockUseResult::Pass;
    };
    if container.blocked(event.world) {
        return BlockUseResult::Pass;
    }
    let Some(player) = event.player.and_then(|player| player.as_player()) else {
        return BlockUseResult::Fail;
    };
    let Some(page) = container.page(0) else {
        return BlockUseResult::Fail;
    };
    if snapshot.state == event.state && open_view(event.world, &player, page, &container) {
        BlockUseResult::Consume
    } else {
        BlockUseResult::Fail
    }
}

fn open_view(
    world: World<'_>,
    player: &Player<'_>,
    page: pages::Page,
    container: &Container,
) -> bool {
    let storage = container.storage;
    let (Some(api), Some(&menu)) = (API.get(), MENU.get()) else {
        return false;
    };
    let view = container.view(page);
    let Some(inventory) = container.inventory() else {
        return false;
    };
    let mask = if view.compression {
        if !compression::admits_view(container, &inventory) || container.lid_blocked(world) {
            return false;
        }
        view.compression_mask
    } else {
        0
    };
    let controls = if view.compression {
        let mut controls = compression::controls(view.position, mask);
        controls.extend(page.next_control(view.position));
        controls.extend(page.compression_memory_control(view.position));
        controls.extend(page.compression_filter_control(view.position));
        controls
    } else {
        page.controls(view.position)
    };
    if !view.reachable(player) {
        return false;
    }
    let slots = ManagedSlots {
        world,
        access: &view.access(page),
        controls: &controls,
        context: &view.encode(),
    };
    let name = names::menu_name(container.data());
    let mut title = if view.compression {
        page.title("Compression Upgrade")
    } else {
        page.title(name.as_deref().unwrap_or(storage.name))
    };
    title.truncate(title.floor_char_boundary(256));
    let load = || view.menu_stacks(Some(world), page, &inventory);
    // Even a zero-upgrade limited barrel has a wide native stack capacity.
    let opened = api.menus.open_recovery(
        player,
        menu,
        view.menu_id(),
        &title,
        slots,
        &view.limits(page),
        Some(menu_capacity),
        if view.compression {
            None
        } else {
            Some(stack_upgrades::convert)
        },
        load,
    );
    if view.compression {
        if opened
            && mask != 0
            && let Ok(actions) = inventory_menu::require_hotbar_actions()
        {
            actions.allow(player, menu, view.menu_id(), mask);
        }
        if opened
            && mask != 0
            && let Ok(actions) = moddedmc_api::multi_entity_cas::require_menu_offhand_debit()
        {
            actions.allow(player, menu, view.menu_id(), mask);
        }
        let ready = opened
            && (mask == 0
                || inventory_menu::require_result_actions()
                    .is_ok_and(|actions| actions.allow(player, menu, view.menu_id(), mask)));
        if ready
            && mask != 0
            && container.shared_bank().is_some()
            && let Ok(debit) = moddedmc_api::multi_entity_cas::require_menu_cursor_debit()
        {
            debit.allow(player, menu, view.menu_id(), mask);
        }
        return ready;
    }
    if opened
        && let Some(slot) = page.filter_slot()
        && let Ok(actions) = inventory_menu::require_result_actions()
    {
        actions.allow(player, menu, view.menu_id(), 1 << slot);
    }
    let opened =
        opened && (view.upgrade_slots < 2 || api.routes.enable(player, menu, view.menu_id()));
    if opened && !storage.is_limited() && page.item_count() > 0 {
        let search = memory::search_settings(inventory.entity_data());
        moddedmc_api::native_screen::physical_search_input::<StorageSearch>(
            player,
            menu,
            view.menu_id(),
            (1u64 << page.item_count()) - 1,
            sophisticated_template_data::SearchSettings::MAX_UNITS,
            search.initial_phrase(|| templates::remember_for(player)),
        );
    }
    opened
}

struct StorageSearch;
impl moddedmc_api::native_screen::PhysicalSearch for StorageSearch {
    fn submit(world: World<'_>, player: &Player<'_>, context: &[u8], phrase: &str) {
        let update = || {
            if !sophisticated_template_data::SearchSettings::valid(phrase) {
                return None;
            }
            let view = View::decode(context)?;
            if view.compression || view.is_tank() || !view.reachable(player) {
                return None;
            }
            let container = Container::load(world, view.position)?;
            let page = container.page(view.page)?;
            if container.storage.is_limited() || container.view(page) != view {
                return None;
            }
            let mut inventory = container.inventory()?;
            let mut search = memory::search_settings(inventory.entity_data());
            if search.remembers(|| templates::remember_for(player)) && search.phrase != phrase {
                search.phrase = phrase.to_owned();
                memory::set_search_settings(inventory.entity_data_mut(), search);
                container.commit(world, inventory).then_some(())?;
            }
            Some(())
        };
        let _ = update();
    }
}

fn menu_capacity(context: &[u8], slot: u8, stack: &[u8], native: u32) -> u32 {
    if infinity::is_context(context) {
        return 0;
    }
    View::decode(context).map_or(native, |view| {
        if view.upgrade_range().contains(&usize::from(slot)) {
            1
        } else {
            stack_limit(view.base_limit, stack, native)
        }
    })
}

fn valid_menu(event: Validity<'_>) -> bool {
    if infinity::is_view(event.inventory) {
        return infinity::valid(&event);
    }
    if decoration::is_menu(event.inventory) {
        return decoration::valid(&event);
    }
    if workstation::is_editor(event.inventory) {
        return workstation::valid(&event);
    }
    if upgrade_menu::is_editor(event.inventory) {
        return upgrade_menu::valid(&event);
    }
    if templates::is_editor(event.inventory) {
        return templates::valid(&event);
    }
    if memory::is_editor(event.inventory) {
        return memory::valid(&event);
    }
    if filter_menu::is_editor(event.inventory) {
        return filter_menu::valid_menu(&event);
    }
    let Some(view) = View::decode(event.context) else {
        return false;
    };
    if view.is_tank() {
        return view.menu_id() == event.inventory
            && view.reachable(&event.player)
            && tanks::menu::visible_view(event.world, view.position) == Some(view);
    }
    view.menu_id() == event.inventory
        && view.reachable(&event.player)
        && Container::load(event.world, view.position).is_some_and(|container| {
            let Some(page) = container.page(view.page) else {
                return false;
            };
            let current = container.view(page);
            if current != view {
                return current.switches_compression(view)
                    && !container.lid_blocked(event.world)
                    && pages::switching_mode(event.world, &event.player, view);
            }
            !view.compression
                || !container.lid_blocked(event.world)
                    && container
                        .inventory()
                        .is_some_and(|inventory| compression::admits_view(&container, &inventory))
        })
}

fn change_inventory(mut event: ManagedChange<'_>) {
    // This read-only result view never accepts a legacy managed slot edit.
    if infinity::is_view(event.change.inventory) || infinity::is_context(event.context) {
        return;
    }
    if memory::is_editor(event.change.inventory) || templates::is_editor(event.change.inventory) {
        return;
    }
    if decoration::is_menu(event.change.inventory) {
        decoration::change(event);
        return;
    }
    if workstation::is_editor(event.change.inventory) {
        workstation::change(event);
        return;
    }
    if upgrade_menu::is_editor(event.change.inventory) {
        upgrade_menu::change(event);
        return;
    }
    let Some(view) = View::decode(event.context) else {
        return;
    };
    if view.is_tank() {
        tanks::menu::change(event, view);
        return;
    }
    let world = event.change.world;
    let Some(container) = Container::load(world, view.position) else {
        return;
    };
    let Some(page) = container.page(view.page) else {
        return;
    };
    if container.view(page) != view {
        return;
    }
    let Some(mut inventory) = container.inventory() else {
        return;
    };
    if view.compression {
        if let Some(change) = compression::change(&mut event, &container, page, view, inventory) {
            if change.ground {
                magnets::changed(world, container.position);
            }
            if change.hopper {
                hopper_upgrades::changed(world, container.position);
            }
            if change.cooking {
                cooking::changed(world, container.position);
            }
            if change.feeding {
                feeding::changed(world, container.position);
            }
            if change.alchemy {
                alchemy::changed(world, container.position);
            }
            if change.view {
                pages::schedule_view_mode(world, event.change.player_uuid, view);
            }
            if change.voided {
                pages::schedule_refresh(world, container.position);
            }
            upgrade_visual::refresh(world, container.position);
            container.update_comparators(world);
        }
        return;
    }
    let Some(before) = event.change.before_slots() else {
        return;
    };
    let removed = before
        .zip(event.change.slots())
        .take(page.item_count())
        .filter_map(|(old, new)| compacting::extracted_id(old?, new));
    let retries = compacting::retries(world, &container, &inventory, removed);
    {
        let Some(mut before) = event.change.before_slots() else {
            return;
        };
        if event.change.slots().len() != page.menu_slots()
            || inventory
                .replace_exact_page(
                    page.range(),
                    before.by_ref().take(page.item_count()),
                    event.change.slots().take(page.item_count()),
                )
                .is_none()
        {
            return;
        }
        if view.upgrade_slots != 0
            && stack_upgrades::change_menu(
                world,
                &container,
                &mut inventory,
                before.take(usize::from(view.upgrade_slots)),
                event
                    .change
                    .slots()
                    .skip(usize::from(view.upgrade_start))
                    .take(usize::from(view.upgrade_slots)),
            )
            .is_none()
        {
            return;
        }
    }
    let Some(before) = event.change.before_slots() else {
        return;
    };
    let mut changed_by_upgrade = false;
    for (offset, (old, new)) in before
        .zip(event.change.slots())
        .take(page.item_count())
        .enumerate()
    {
        if let Some(stack) = new.filter(|stack| Some(*stack) != old) {
            let index = page.range().start + offset;
            if voiding::gui(&inventory, container.storage, stack) {
                changed_by_upgrade |= inventory.clear_slot(index);
            } else {
                changed_by_upgrade |=
                    compacting::on_insert(world, container.storage, &mut inventory, stack, true);
            }
        }
    }
    let installed_compression = compression::has_mode(inventory.entity_data());
    let committed = event.commit_external(|| container.commit(world, inventory));
    if committed {
        if installed_compression {
            pages::schedule_view_mode(world, event.change.player_uuid, view);
        }
        hopper_upgrades::changed(world, container.position);
        upgrade_visual::refresh(world, container.position);
        magnets::changed(world, container.position);
        feeding::changed(world, container.position);
        alchemy::changed(world, container.position);
        cooking::changed(world, container.position);
        container.update_comparators(world);
        if container.storage.is_limited() {
            limited_visual::changed(world, view.position);
        } else if container.storage.family == crate::blocks::Family::Barrel {
            ordinary_display::cargo_changed(world, view.position);
        }
        compacting::schedule(world, retries);
        if changed_by_upgrade {
            pages::schedule_refresh(world, container.position);
        }
    }
}

fn comparator(world: World<'_>, pos: Pos, state: u32) -> u8 {
    let Some(storage) = storage(state) else {
        return tanks::comparator(world, pos, state);
    };
    let filled = || {
        let api = API.get()?;
        let single = if storage.family == Family::Chest && double_chests::is_double(state) {
            None
        } else {
            Some(Inventory::read_storage(&world.entity(pos)?, storage)?)
        };
        let (inventory, profile) = match single {
            Some(inventory) if !linked_storage::is_marked(inventory.entity_data()) => {
                (inventory, storage)
            }
            _ => {
                let container = Container::load(world, pos)?;
                (container.inventory()?, container.storage)
            }
        };
        if infinity::has(inventory.entity_data()) {
            return infinity::comparator(profile, &inventory);
        }
        let mut fill = 0.0;
        let base_limit = stack_upgrades::base_limit(profile, inventory.entity_data());
        for (count, template) in inventory.batches() {
            let info = api.stacks.info(&template)?;
            let limit = stack_limit(base_limit, &template, info.max_count);
            fill += f64::from(count as f32 / limit as f32);
        }
        Some(inventory::signal(fill, inventory.capacity()))
    };
    filled().unwrap_or_default()
}

fn drop_contents(world: World<'_>, event: &ContentEvent) {
    let Some(before) = storage(event.previous) else {
        return;
    };
    if event.reason == content::MOVED_STATE_CHANGED
        || storage(event.state).is_some_and(|after| after.id == before.id)
    {
        return;
    }
    // The replacement hook runs before the old block entity is removed.
    let Some(saved) = world.block_entity(event.position) else {
        return;
    };
    if shulkers::has_portable_contents(before, &saved)
        && shulkers::portable(before, &saved, event.previous).is_some()
    {
        return;
    }
    let Some(mut inventory) = Inventory::read_storage(&saved, before) else {
        return;
    };
    // Journaled replacements publish their new entity before notifying content
    // listeners. Only the replaced entity owns the drops, never its successor.
    if !matches!(inventory.entity_data().get("id"), Some(fastnbt::Value::String(id)) if id == before.id)
    {
        return;
    }
    // The retained image above is the actual replaced ordinary block, so
    // known paid ordinary auxiliary layouts may return their real compression
    // wrappers too. Linked, paired and portable images remain strict.
    inventory.admit_ordinary_auxiliary_layout(before, &saved);
    let pos = event.position;
    let origin = [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 0.5,
        f64::from(pos.z) + 0.5,
    ];
    // A saved stack can legitimately exceed today's insertion limit after
    // changing configuration or splitting a chest. Its exact contents must
    // still be conserved when the block is destroyed.
    drop_batches(world, origin, &inventory);
    stack_upgrades::drop_installed(world, origin, before, &inventory);
}

fn drop_batches(world: World<'_>, origin: [f64; 3], inventory: &Inventory) {
    let Some(api) = API.get() else {
        return;
    };
    for (mut count, template) in inventory.batches() {
        let Some(info) = api.stacks.info(&template) else {
            continue;
        };
        if info.max_count == 0 {
            moddedmc_api::error("sophisticated-storage: invalid stored item count");
            continue;
        }
        let Ok(mut stack) = fastnbt::from_bytes::<inventory::Compound>(&template) else {
            continue;
        };
        while count > 0 {
            let drop = count.min(info.max_count);
            stack.insert("count".into(), fastnbt::Value::Int(drop as i32));
            let Ok(bytes) = fastnbt::to_bytes(&stack) else {
                break;
            };
            if api
                .stacks
                .spawn(world, origin, [0.0, 0.15, 0.0], &bytes)
                .is_none()
            {
                moddedmc_api::error("sophisticated-storage: failed to drop stored items");
                break;
            }
            count -= drop;
        }
    }
}

moddedmc_api::export_mod!(SophisticatedStorage);
