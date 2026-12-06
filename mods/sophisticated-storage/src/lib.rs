mod automation;
mod blocks;
mod inventory;
mod packing;
mod pages;
mod shulkers;
mod tape_visual;
mod tiers;
mod wood;

use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Mod, Player, Pos, RegistrationError, Registry,
    content::{self, Content, ContentEvent, EntitySnapshot, World, WorldExtension},
    entities::{self, EntitiesExtension},
    interaction::{self, BlockUseResult, Interaction, InteractionExtension, UseBlock},
    inventory_menu::{self, Access, Managed, ManagedChange, ManagedSlots, MenuKind, Validity},
    stacks::{self, ItemStacks},
};

use blocks::{Family, Storage, storage};
use inventory::Inventory;

const STORAGE_ACCESS: Access = Access {
    take: true,
    insert: true,
};
const BLOCK_REACH_SQUARED: f64 = 64.0;

struct Interfaces {
    content: Content,
    interaction: Interaction,
    menus: Managed,
    stacks: ItemStacks,
}

static API: OnceLock<Interfaces> = OnceLock::new();
static MENU: OnceLock<MenuKind> = OnceLock::new();

struct SophisticatedStorage;

impl Mod for SophisticatedStorage {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let content = content::require()?;
        moddedmc_api::block_physics::require()?.require_state_predicates()?;
        content.require_block_material()?;
        content.require_dynamic_comparator_output()?;
        content.require_replaced()?;
        content.require_extension(WorldExtension::BlockEntities)?;
        content.require_extension(WorldExtension::ContentEntityTransaction)?;
        content.require_extension(WorldExtension::FluidId)?;
        content.require_extension(WorldExtension::ChestObstruction)?;
        let interaction = interaction::require()?;
        interaction.require_extension(InteractionExtension::BlockUse)?;
        interaction.require_extension(InteractionExtension::HandBlockStateTransaction)?;
        content.require_extension(WorldExtension::ContentEntityReplacement)?;
        shulkers::require(content, interaction)?;
        packing::require(interaction)?;
        interaction.require_extension(InteractionExtension::BlockItemPlaced)?;
        moddedmc_api::block_displays::require()?;
        let stacks = stacks::require()?;
        stacks.require_portable_block_entity()?;
        entities::require()?.require_extension(EntitiesExtension::Player)?;
        inventory_menu::require_durable_checkpoint()?;
        automation::require()?;
        pages::require()?;
        let _ = API.set(Interfaces {
            content,
            interaction,
            menus: inventory_menu::require_managed()?,
            stacks,
        });
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let api = API.get().ok_or(RegistrationError::InvalidDefinition)?;
        blocks::register(api.content, registry)?;
        shulkers::register(api.content, api.interaction, registry)?;
        packing::register(registry)?;
        tiers::register(registry)?;
        api.interaction
            .on_block_item_placed(registry, wood::placed)?;
        let blocks: Vec<_> = blocks::STORAGE.iter().map(|storage| storage.id).collect();
        api.content
            .on_comparator_output(registry, &blocks, comparator)?;
        api.content.on_replaced(registry, drop_contents)?;
        api.content.on_tick(registry, tick)?;
        automation::register(registry, &blocks)?;
        api.interaction.on_use_block(registry, use_storage)?;
        let menu = api.menus.register(
            registry,
            change_inventory,
            pages::action,
            valid_menu,
            shulkers::allows_menu,
            |_, _| (1 << pages::MAX_MENU_SLOTS) - 1,
        )?;
        MENU.set(menu).map_err(|_| RegistrationError::DuplicateId)
    }
}

fn tick(world: World<'_>, time: u64, events: &[ContentEvent]) {
    pages::tick(world, time, events);
    tape_visual::tick(world, events);
    for event in events {
        if event.reason != content::UNLOADED {
            shulkers::restore_color(world, event);
        }
    }
}

#[derive(Clone, Copy)]
struct View {
    position: Pos,
    incarnation: u64,
    page: u8,
    reject_shulkers: bool,
}

impl View {
    fn encode(self) -> [u8; 22] {
        let mut context = [0; 22];
        context[..4].copy_from_slice(&self.position.x.to_le_bytes());
        context[4..8].copy_from_slice(&self.position.y.to_le_bytes());
        context[8..12].copy_from_slice(&self.position.z.to_le_bytes());
        context[12..20].copy_from_slice(&self.incarnation.to_le_bytes());
        context[20] = self.page;
        context[21] = u8::from(self.reject_shulkers);
        context
    }

    fn decode(context: &[u8]) -> Option<Self> {
        Some(Self {
            position: Pos {
                x: i32::from_le_bytes(context.get(..4)?.try_into().ok()?),
                y: i32::from_le_bytes(context.get(4..8)?.try_into().ok()?),
                z: i32::from_le_bytes(context.get(8..12)?.try_into().ok()?),
            },
            incarnation: u64::from_le_bytes(context.get(12..20)?.try_into().ok()?),
            page: *context.get(20)?,
            reject_shulkers: *context.get(21)? != 0,
        })
    }

    fn menu_id(self) -> u64 {
        self.incarnation * pages::ID_STRIDE + u64::from(self.page)
    }

    fn reachable(self, player: &Player<'_>) -> bool {
        let player = player.position();
        let dx = player.x - f64::from(self.position.x) - 0.5;
        let dy = player.y - f64::from(self.position.y) - 0.5;
        let dz = player.z - f64::from(self.position.z) - 0.5;
        dx * dx + dy * dy + dz * dz <= BLOCK_REACH_SQUARED
    }
}

fn use_storage(event: &mut UseBlock<'_>) -> BlockUseResult {
    let Some(storage) = storage(event.state) else {
        return BlockUseResult::Pass;
    };
    if !event.main_hand {
        return BlockUseResult::Pass;
    }
    let Some(snapshot) = event.world.entity_snapshot(event.position) else {
        return BlockUseResult::Fail;
    };
    if packing::is_packed_bytes(&snapshot.nbt) {
        return if event.with_item {
            BlockUseResult::Fail
        } else {
            BlockUseResult::Pass
        };
    }
    if let Some(result) =
        packing::pack(event, storage, &snapshot).or_else(|| tiers::apply(event, storage, &snapshot))
    {
        return result;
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

    if storage.family == Family::Chest && event.world.chest_blocked(event.position) != Some(false) {
        return BlockUseResult::Pass;
    }
    let Some(player) = event.player.and_then(|player| player.as_player()) else {
        return BlockUseResult::Fail;
    };
    let view = View {
        position: event.position,
        incarnation: snapshot.incarnation,
        page: 0,
        reject_shulkers: storage.family == Family::Shulker,
    };
    if snapshot.state == event.state && open_view(event.world, &player, view, storage, &snapshot) {
        BlockUseResult::Consume
    } else {
        BlockUseResult::Fail
    }
}

fn open_view(
    world: World<'_>,
    player: &Player<'_>,
    view: View,
    storage: &Storage,
    snapshot: &EntitySnapshot,
) -> bool {
    let (Some(api), Some(&menu), Some(page)) = (
        API.get(),
        MENU.get(),
        pages::Page::new(storage.slots, view.page),
    ) else {
        return false;
    };
    let controls = page.controls(view.position);
    !packing::is_packed_bytes(&snapshot.nbt)
        && view.reachable(player)
        && api.menus.open(
            player,
            menu,
            view.menu_id(),
            &page.title(storage.name),
            ManagedSlots {
                world,
                access: &page.access(),
                controls: &controls,
                context: &view.encode(),
            },
            || page.stacks(&Inventory::read(&snapshot.nbt, storage.slots)?),
        )
}

fn valid_menu(event: Validity<'_>) -> bool {
    let Some(view) = View::decode(event.context) else {
        return false;
    };
    view.reachable(&event.player)
        && event
            .world
            .entity_snapshot(view.position)
            .is_some_and(|snapshot| {
                snapshot.incarnation == view.incarnation
                    && !packing::is_packed_bytes(&snapshot.nbt)
                    && storage(snapshot.state)
                        .is_some_and(|storage| pages::Page::new(storage.slots, view.page).is_some())
            })
}

fn change_inventory(mut event: ManagedChange<'_>) {
    let Some(view) = View::decode(event.context) else {
        return;
    };
    let world = event.change.world;
    let Some(snapshot) = world.entity_snapshot(view.position) else {
        return;
    };
    if snapshot.incarnation != view.incarnation || packing::is_packed_bytes(&snapshot.nbt) {
        return;
    }
    let Some(storage) = storage(snapshot.state) else {
        return;
    };
    let Some(mut inventory) = Inventory::read(&snapshot.nbt, storage.slots) else {
        return;
    };
    let Some(before) = event.change.before_slots() else {
        return;
    };
    let Some(page) = pages::Page::new(storage.slots, view.page) else {
        return;
    };
    if !inventory.matches_page(page.range(), before.take(page.item_count()))
        || event.change.slots().len() != page.menu_slots()
    {
        return;
    }
    let Some(next) =
        inventory.replace_page(page.range(), event.change.slots().take(page.item_count()))
    else {
        return;
    };
    if event.commit_block_entity(view.position, &snapshot, &next) {
        world.update_comparator_output(view.position);
    }
}

fn comparator(world: World<'_>, pos: Pos, state: u32) -> u8 {
    let filled = || {
        let api = API.get()?;
        let storage = storage(state)?;
        let inventory = Inventory::read(&world.entity(pos)?, storage.slots)?;
        let mut fill = 0.0;
        for stack in inventory.stacks()?.iter().flatten() {
            let info = api.stacks.info(stack)?;
            fill += f64::from(info.count as f32 / info.max_count as f32);
        }
        Some(inventory::signal(fill, storage.slots))
    };
    filled().unwrap_or_default()
}

fn drop_contents(world: World<'_>, event: &ContentEvent) {
    let (Some(api), Some(before)) = (API.get(), storage(event.previous)) else {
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
    let Some(stacks) =
        Inventory::read(&saved, before.slots).and_then(|inventory| inventory.stacks())
    else {
        return;
    };
    let pos = event.position;
    let origin = [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 0.5,
        f64::from(pos.z) + 0.5,
    ];
    for stack in stacks.iter().flatten() {
        if api
            .stacks
            .spawn(world, origin, [0.0, 0.15, 0.0], stack)
            .is_none()
        {
            moddedmc_api::error("sophisticated-storage: failed to drop stored items");
        }
    }
}

moddedmc_api::export_mod!(SophisticatedStorage);
