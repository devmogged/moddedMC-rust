mod automation;
mod inventory;
mod pages;

use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Mod, Player, Pos, RegistrationError, Registry,
    content::{
        self, Block, BlockMaterial, Content, ContentEvent, EntitySnapshot, Placement, State, World,
        WorldExtension,
    },
    entities::{self, EntitiesExtension},
    interaction::{self, BlockUseResult, Interaction, InteractionExtension, UseBlock},
    inventory_menu::{self, Access, Managed, ManagedChange, ManagedSlots, MenuKind, Validity},
    stacks::{self, ItemStacks},
};

use inventory::Inventory;

struct Barrel {
    id: &'static str,
    name: &'static str,
    slots: usize,
}

const BARRELS: &[Barrel] = &[
    Barrel {
        id: "sophisticatedstorage:barrel",
        name: "Barrel",
        slots: 27,
    },
    Barrel {
        id: "sophisticatedstorage:copper_barrel",
        name: "Copper Barrel",
        slots: 45,
    },
    Barrel {
        id: "sophisticatedstorage:iron_barrel",
        name: "Iron Barrel",
        slots: 54,
    },
    Barrel {
        id: "sophisticatedstorage:gold_barrel",
        name: "Gold Barrel",
        slots: 81,
    },
    Barrel {
        id: "sophisticatedstorage:diamond_barrel",
        name: "Diamond Barrel",
        slots: 108,
    },
    Barrel {
        id: "sophisticatedstorage:netherite_barrel",
        name: "Netherite Barrel",
        slots: 132,
    },
];

const FACES: [(&str, i16, i16); 6] = [
    ("north", 90, 0),
    ("east", 90, 90),
    ("south", 90, 180),
    ("west", 90, 270),
    ("up", 0, 0),
    ("down", 180, 0),
];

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
        content.require_block_material()?;
        content.require_dynamic_comparator_output()?;
        content.require_replaced()?;
        content.require_extension(WorldExtension::BlockEntities)?;
        content.require_extension(WorldExtension::ContentEntityTransaction)?;
        let interaction = interaction::require()?;
        interaction.require_extension(InteractionExtension::BlockUse)?;
        entities::require()?.require_extension(EntitiesExtension::Player)?;
        inventory_menu::require_durable_checkpoint()?;
        automation::require()?;
        pages::require()?;
        let _ = API.set(Interfaces {
            content,
            interaction,
            menus: inventory_menu::require_managed()?,
            stacks: stacks::require()?,
        });
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let api = API.get().ok_or(RegistrationError::InvalidDefinition)?;
        let properties = FACES.map(|(face, _, _)| format!("facing={face}"));
        let physical =
            FACES.map(|(face, _, _)| format!("minecraft:barrel[facing={face},open=false]"));
        let states = std::array::from_fn::<_, 6, _>(|index| State {
            properties: &properties[index],
            physical: &physical[index],
            model: "minecraft:block/barrel",
            rotating_model: "",
            x: FACES[index].1,
            y: FACES[index].2,
            orientation: [0.0, 0.0, 0.0, 1.0],
            shape: &[],
        });
        for barrel in BARRELS {
            api.content.add_block(
                registry,
                &Block {
                    id: barrel.id,
                    display_name: barrel.name,
                    entity: barrel.id,
                    item_model: "minecraft:block/barrel",
                    states: &states,
                },
                Some(place),
            )?;
            api.content.set_block_material(
                registry,
                barrel.id,
                &BlockMaterial {
                    template: "minecraft:barrel",
                    hardness: None,
                    map_color: None,
                },
            )?;
        }

        let blocks: Vec<_> = BARRELS.iter().map(|barrel| barrel.id).collect();
        api.content
            .on_comparator_output(registry, &blocks, comparator)?;
        api.content.on_replaced(registry, drop_contents)?;
        api.content.on_tick(registry, pages::tick)?;
        automation::register(registry, &blocks)?;
        api.interaction.on_use_block(registry, use_barrel)?;
        let menu = api.menus.register(
            registry,
            change_inventory,
            pages::action,
            valid_menu,
            |_, _, _| true,
            |_, _| (1 << pages::MAX_MENU_SLOTS) - 1,
        )?;
        MENU.set(menu).map_err(|_| RegistrationError::DuplicateId)
    }
}

fn barrel(state: u32) -> Option<&'static Barrel> {
    let selector = API.get()?.content.describe_state(state)?;
    let id = selector.split('[').next()?;
    BARRELS.iter().find(|barrel| barrel.id == id)
}

fn place(placement: Placement<'_>) -> Option<u32> {
    if !placement.pitch.is_finite() || !placement.yaw.is_finite() {
        return None;
    }
    let barrel = barrel(placement.state)?;
    let (pitch, yaw) = (placement.pitch.to_radians(), placement.yaw.to_radians());
    let (x, y, z) = (
        -yaw.sin() * pitch.cos(),
        -pitch.sin(),
        yaw.cos() * pitch.cos(),
    );
    // Point against the dominant axis of the player's look vector.
    let face = if x.abs() > z.abs() && x.abs() > y.abs() {
        if x > 0.0 { "west" } else { "east" }
    } else if y.abs() > z.abs() {
        if y > 0.0 { "down" } else { "up" }
    } else if z > 0.0 {
        "north"
    } else {
        "south"
    };
    API.get()?
        .content
        .state(&format!("{}[facing={face}]", barrel.id))
}

#[derive(Clone, Copy)]
struct View {
    position: Pos,
    incarnation: u64,
    page: u8,
}

impl View {
    fn encode(self) -> [u8; 21] {
        let mut context = [0; 21];
        context[..4].copy_from_slice(&self.position.x.to_le_bytes());
        context[4..8].copy_from_slice(&self.position.y.to_le_bytes());
        context[8..12].copy_from_slice(&self.position.z.to_le_bytes());
        context[12..20].copy_from_slice(&self.incarnation.to_le_bytes());
        context[20] = self.page;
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

fn use_barrel(event: &mut UseBlock<'_>) -> BlockUseResult {
    let Some(barrel) = barrel(event.state) else {
        return BlockUseResult::Pass;
    };
    if !event.main_hand {
        return BlockUseResult::Pass;
    }
    if event.with_item {
        return BlockUseResult::TryEmptyHand;
    }

    let (Some(player), Some(snapshot)) = (
        event.player.and_then(|player| player.as_player()),
        event.world.entity_snapshot(event.position),
    ) else {
        return BlockUseResult::Fail;
    };
    let view = View {
        position: event.position,
        incarnation: snapshot.incarnation,
        page: 0,
    };
    if snapshot.state == event.state && open_view(event.world, &player, view, barrel, &snapshot) {
        BlockUseResult::Consume
    } else {
        BlockUseResult::Fail
    }
}

fn open_view(
    world: World<'_>,
    player: &Player<'_>,
    view: View,
    barrel: &Barrel,
    snapshot: &EntitySnapshot,
) -> bool {
    let (Some(api), Some(&menu), Some(page)) = (
        API.get(),
        MENU.get(),
        pages::Page::new(barrel.slots, view.page),
    ) else {
        return false;
    };
    let controls = page.controls(view.position);
    view.reachable(player)
        && api.menus.open(
            player,
            menu,
            view.menu_id(),
            &page.title(barrel.name),
            ManagedSlots {
                world,
                access: &page.access(),
                controls: &controls,
                context: &view.encode(),
            },
            || page.stacks(&Inventory::read(&snapshot.nbt, barrel.slots)?),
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
                    && barrel(snapshot.state)
                        .is_some_and(|barrel| pages::Page::new(barrel.slots, view.page).is_some())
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
    if snapshot.incarnation != view.incarnation {
        return;
    }
    let Some(barrel) = barrel(snapshot.state) else {
        return;
    };
    let Some(mut inventory) = Inventory::read(&snapshot.nbt, barrel.slots) else {
        return;
    };
    let Some(before) = event.change.before_slots() else {
        return;
    };
    let Some(page) = pages::Page::new(barrel.slots, view.page) else {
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
        let barrel = barrel(state)?;
        let inventory = Inventory::read(&world.entity(pos)?, barrel.slots)?;
        let mut fill = 0.0;
        for stack in inventory.stacks()?.iter().flatten() {
            let info = api.stacks.info(stack)?;
            fill += f64::from(info.count as f32 / info.max_count as f32);
        }
        Some(inventory::signal(fill, barrel.slots))
    };
    filled().unwrap_or_default()
}

fn drop_contents(world: World<'_>, event: &ContentEvent) {
    let (Some(api), Some(before)) = (API.get(), barrel(event.previous)) else {
        return;
    };
    if event.reason == content::MOVED_STATE_CHANGED
        || barrel(event.state).is_some_and(|after| after.id == before.id)
    {
        return;
    }
    // The replacement hook runs before the old block entity is removed.
    let Some(stacks) = world
        .block_entity(event.position)
        .and_then(|bytes| Inventory::read(&bytes, before.slots)?.stacks())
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
            moddedmc_api::error("sophisticated-storage: failed to drop barrel contents");
        }
    }
}

moddedmc_api::export_mod!(SophisticatedStorage);
