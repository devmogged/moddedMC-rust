//! Persistent, paged ship holds using the host's managed inventory transactions.
use crate::{
    API, LIVE, SHIP_ACTION_LOCK,
    ammo::AmmoStock,
    ship::{Ship, TYPES},
    supplies,
};
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Menu, MenuButton, Player, RegistrationError, Registry,
    abi::MENU_ROUTE_PLAYER_FALLBACK,
    content::World,
    entities::Entity,
    inventory_menu::{
        self, Access, Action, Managed, ManagedChange, ManagedSlots, MenuKind, Validity,
    },
    native_entity::{self, DataEdit, PayloadEdit, Transactions},
    stacks::{self, ItemStacks},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
};

type Stack = HashMap<String, Value>;
static MENUS: OnceLock<Managed> = OnceLock::new();
static MENU: OnceLock<MenuKind> = OnceLock::new();
static SCREENS: OnceLock<moddedmc_api::native_screen::Screens> = OnceLock::new();
static STACKS: OnceLock<ItemStacks> = OnceLock::new();
static TRANSACTIONS: OnceLock<Transactions> = OnceLock::new();
static CARGO_LOCK: Mutex<()> = Mutex::new(());
const LAYOUT_KEY: &str = "smallships:cargo_layout";
const FITTINGS_PAGE: usize = 255;
const FITTINGS_SLOTS: usize = 9;

// ContainerShip divides released capacities into equal pages of at most six rows.
fn layout(kind: usize) -> Option<(usize, usize)> {
    let total = *[108, 162, 54, 135, 54, 81, 216].get(kind)?;
    capacity_layout(total)
}

pub(crate) fn capacity_layout(total: usize) -> Option<(usize, usize)> {
    if !(9..=432).contains(&total) || !total.is_multiple_of(9) {
        return None;
    }
    let page = (1..=6)
        .rev()
        .map(|rows| rows * 9)
        .find(|n| total.is_multiple_of(*n))?;
    // Leave room for layout metadata and cannon data in a 32-edit actor CAS.
    (total / page <= 30).then_some((total / page, page))
}

fn saved_layout(ship: Entity<'_>, kind: usize) -> Option<(usize, usize)> {
    match ship.data(LAYOUT_KEY) {
        None => layout(kind),
        Some(bytes) => capacity_layout(
            usize::try_from(fastnbt::from_bytes::<SavedLayout>(&bytes).ok()?.total).ok()?,
        ),
    }
}

#[derive(Serialize, Deserialize)]
struct SavedLayout {
    total: i32,
}

fn resized_slots(mut slots: Vec<Stack>, total: usize) -> Option<Vec<Stack>> {
    if slots
        .get(total..)
        .is_some_and(|tail| tail.iter().any(|slot| !slot.is_empty()))
    {
        return None;
    }
    slots.resize_with(total, Stack::new);
    Some(slots)
}

/// Migrate the saved pages and their layout together. A shrink with occupied
/// overflow waits until the owner empties those slots; nothing is discarded.
pub(crate) fn ensure_layout(
    world: World<'_>,
    ship: Entity<'_>,
    uuid: [u8; 16],
    kind: usize,
) -> Option<bool> {
    let _guard = CARGO_LOCK.lock().unwrap();
    let (old_pages, old_count) = saved_layout(ship, kind)?;
    let total = crate::config::get().hold_capacity(kind);
    let (new_pages, new_count) = capacity_layout(total)?;
    if (old_pages, old_count) == (new_pages, new_count) {
        return Some(false);
    }
    let mut slots = Vec::with_capacity(old_pages * old_count);
    let keys: Vec<_> = (0..old_pages.max(new_pages)).map(key).collect();
    let before: Vec<_> = keys.iter().map(|key| ship.data(key)).collect();
    for page in before.iter().take(old_pages) {
        slots.extend(Hold::decode(page.as_deref(), old_count)?.slots);
    }
    // An unexpected page outside the saved layout is not ours to overwrite.
    if before.iter().skip(old_pages).any(Option::is_some) {
        return None;
    }
    let slots = resized_slots(slots, total)?;
    let after: Vec<_> = slots
        .chunks(new_count)
        .map(|slots| {
            if slots.iter().all(Stack::is_empty) {
                Some(None)
            } else {
                Some(Some(
                    fastnbt::to_bytes(&Hold {
                        slots: slots.to_vec(),
                    })
                    .ok()?,
                ))
            }
        })
        .collect::<Option<_>>()?;
    let before_layout = ship.data(LAYOUT_KEY);
    let after_layout = fastnbt::to_bytes(&SavedLayout {
        total: total as i32,
    })
    .ok()?;
    let mut edits = vec![DataEdit {
        key: LAYOUT_KEY,
        expected: before_layout.as_deref(),
        replacement: Some(&after_layout),
    }];
    for (i, key) in keys.iter().enumerate() {
        let expected = before[i].as_deref();
        let replacement = after.get(i).and_then(Option::as_deref);
        if expected != replacement {
            edits.push(DataEdit {
                key,
                expected,
                replacement,
            });
        }
    }
    TRANSACTIONS
        .get()?
        .compare(world, ship, uuid, None, &[], None, &edits)
        .then_some(true)
}

#[derive(Serialize, Deserialize)]
struct Hold {
    slots: Vec<Stack>,
}

pub(crate) struct CargoPage {
    pub key: String,
    pub before: Option<Vec<u8>>,
    hold: Hold,
    changed: bool,
}

impl CargoPage {
    pub fn slots(&self) -> &[Stack] {
        &self.hold.slots
    }

    pub fn debit(&mut self, slot: usize, amount: i32) -> Option<()> {
        supplies::take(self.hold.slots.get_mut(slot)?, amount)?;
        self.changed = true;
        Some(())
    }

    pub(crate) fn insert_first_empty(&mut self, stack: &Stack) -> bool {
        let Some(slot) = self.hold.slots.iter_mut().find(|slot| slot.is_empty()) else {
            return false;
        };
        *slot = stack.clone();
        self.changed = true;
        true
    }

    pub fn replacement(&self) -> Option<Option<Vec<u8>>> {
        if self.changed {
            Some(Some(fastnbt::to_bytes(&self.hold).ok()?))
        } else {
            Some(None)
        }
    }
}

pub(crate) fn pages(ship: Entity<'_>, kind: usize) -> Option<Vec<CargoPage>> {
    let (pages, count) = saved_layout(ship, kind)?;
    (0..pages)
        .map(|page| {
            let key = key(page);
            let before = ship.data(&key);
            let hold = Hold::decode(before.as_deref(), count)?;
            Some(CargoPage {
                key,
                before,
                hold,
                changed: false,
            })
        })
        .collect()
}

fn key(page: usize) -> String {
    format!("smallships:cargo/{page}")
}

impl Hold {
    fn load(ship: Entity<'_>, page: usize, count: usize) -> Option<Self> {
        Self::decode(ship.data(&key(page)).as_deref(), count)
    }

    fn decode(saved: Option<&[u8]>, count: usize) -> Option<Self> {
        match saved {
            None => Some(Self {
                slots: vec![Stack::new(); count],
            }),
            Some(bytes) => {
                let hold: Self = fastnbt::from_bytes(bytes).ok()?;
                (hold.slots.len() == count).then_some(hold)
            }
        }
    }

    fn encode_slots(&self) -> Option<Vec<Option<Vec<u8>>>> {
        self.slots
            .iter()
            .map(|stack| {
                if stack.is_empty() {
                    Some(None)
                } else {
                    fastnbt::to_bytes(stack).ok().map(Some)
                }
            })
            .collect()
    }

    fn matches_page(saved: Option<&[u8]>, before: &[Stack], count: usize) -> bool {
        if before.len() != count {
            return false;
        }
        match saved {
            Some(bytes) => {
                fastnbt::from_bytes::<Self>(bytes).is_ok_and(|hold| hold.slots == before)
            }
            None => before.iter().all(Stack::is_empty),
        }
    }

    fn fill(&self) -> f64 {
        let Some(stacks) = STACKS.get() else {
            return 0.;
        };
        self.slots
            .iter()
            .filter(|slot| !slot.is_empty())
            .filter_map(|slot| stacks.info(&fastnbt::to_bytes(slot).ok()?))
            .map(|info| f64::from(info.count) / f64::from(info.max_count.max(1)))
            .sum::<f64>()
            / self.slots.len() as f64
    }
}

pub fn page_fills(ship: Entity<'_>, kind: usize) -> Vec<f64> {
    let Some((pages, count)) = saved_layout(ship, kind) else {
        return Vec::new();
    };
    (0..pages)
        .map(|page| Hold::load(ship, page, count).map_or(0., |hold| hold.fill()))
        .collect()
}

/// Read all persisted pages in release slot order, without opening a menu or
/// writing an actor record. Player slots are sampled separately.
pub(crate) fn ammo_snapshot(ship: Entity<'_>, kind: usize) -> Option<Vec<Option<AmmoStock>>> {
    let _guard = CARGO_LOCK.lock().unwrap();
    let (pages, count) = saved_layout(ship, kind)?;
    let mut slots = Vec::with_capacity(pages * count);
    for page in 0..pages {
        let hold = Hold::load(ship, page, count)?;
        for stack in &hold.slots {
            slots.push(AmmoStock::from_stack(stack)?);
        }
    }
    Some(slots)
}

pub fn fill_fraction(fills: &[f64]) -> f64 {
    if fills.is_empty() {
        0.
    } else {
        // ContainerShip.java:302-312,356-360,415-418 stores a whole percent
        // of the complete hold, not a separately rounded percentage per page.
        let fraction = fills.iter().sum::<f64>() / fills.len() as f64;
        (fraction.clamp(0., 1.) * 100.).floor() / 100.
    }
}

pub fn start() -> Result<(), InterfaceUnavailable> {
    let _ = MENUS.set(inventory_menu::require_managed()?);
    inventory_menu::require_durable_checkpoint()?;
    let _ = SCREENS.set(moddedmc_api::native_screen::require()?);
    let _ = TRANSACTIONS.set(native_entity::require_transactions()?);
    let _ = STACKS.set(stacks::require()?);
    Ok(())
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let menus = MENUS.get().ok_or(RegistrationError::InvalidDefinition)?;
    let _ = MENU.set(menus.register(registry, changed, action, valid, accepts, route)?);
    Ok(())
}

fn action(_: Action<'_>) {}

// Context carries full UUID, hull kind, page. Numeric entity IDs may be recycled.
fn context(uuid: [u8; 16], kind: usize, page: usize, total: usize) -> [u8; 20] {
    let mut data = [0; 20];
    data[..16].copy_from_slice(&uuid);
    data[16] = kind as u8;
    data[17] = page as u8;
    data[18..].copy_from_slice(&(total as u16).to_be_bytes());
    data
}

fn decode(data: &[u8]) -> Option<([u8; 16], usize, usize, usize)> {
    let data: &[u8; 20] = data.try_into().ok()?;
    let kind = usize::from(data[16]);
    let page = usize::from(data[17]);
    layout(kind)?;
    let (pages, count) = capacity_layout(usize::from(u16::from_be_bytes([data[18], data[19]])))?;
    let count = if page == FITTINGS_PAGE {
        FITTINGS_SLOTS
    } else if page < pages {
        count
    } else {
        return None;
    };
    Some((data[..16].try_into().unwrap(), kind, page, count))
}

fn inventory(ship: i32, page: usize) -> u64 {
    (page as u64) << 32 | u64::from(ship as u32)
}

fn identity(ship: Entity<'_>, uuid: [u8; 16], kind: usize) -> bool {
    API.get()
        .is_some_and(|api| api.mobs.uuid(ship) == Some(uuid))
        && LIVE
            .lock()
            .unwrap()
            .get(&ship.id())
            .is_some_and(|live| live.uuid == uuid && live.kind == kind)
}

fn nearby(player: Entity<'_>, ship: Entity<'_>) -> bool {
    player.view().zip(ship.view()).is_some_and(|(p, s)| {
        p.position
            .iter()
            .zip(s.position)
            .map(|(a, b)| (a - b).powi(2))
            .sum::<f64>()
            < 64.
    })
}

// Fabric ContainerUtilityImpl.java:34-36 uses the ship's name for the menu.
fn hold_title(kind: usize, name: Option<&str>, page: Option<(usize, usize)>) -> String {
    let suffix = page.map_or_else(String::new, |(page, pages)| {
        format!(" ({}/{pages})", page + 1)
    });
    if let Some(name) = name {
        let title = format!("{name} hold{suffix}");
        // The stock managed menu accepts at most 256 UTF-8 bytes.
        if title.len() <= 256 {
            return title;
        }
    }
    let mut name = TYPES[kind].to_owned();
    name[..1].make_ascii_uppercase();
    format!("{name} hold{suffix}")
}

fn saved_ship(ship: Entity<'_>, kind: usize) -> Option<(Vec<u8>, Ship)> {
    let bytes = API.get()?.actors.data(ship)?;
    let state: Ship = serde_json::from_slice(&bytes).ok()?;
    (state.kind == kind && state.valid()).then_some((bytes, state))
}

fn hold_name(ship: Entity<'_>, kind: usize) -> Option<String> {
    let (_, state) = saved_ship(ship, kind)?;
    let name = crate::name_tag::published_name(&state)?;
    moddedmc_api::text_localization::require()
        .ok()?
        .resolve(&name)
}

fn open(
    player: &Player<'_>,
    world: World<'_>,
    ship: Entity<'_>,
    uuid: [u8; 16],
    kind: usize,
    page: usize,
) -> bool {
    let (Some(menus), Some(menu), Some(screens), Some((pages, count))) = (
        MENUS.get(),
        MENU.get(),
        SCREENS.get(),
        saved_layout(ship, kind),
    ) else {
        return false;
    };
    let fittings = page == FITTINGS_PAGE;
    if (!fittings && page >= pages)
        || !identity(ship, uuid, kind)
        || crate::dockyard::working(world, ship)
    {
        return false;
    }
    let ctx = context(uuid, kind, page, pages * count);
    if fittings {
        let mut access = [Access {
            take: false,
            insert: false,
        }; FITTINGS_SLOTS];
        access[0].take = true;
        return menus.open(
            player,
            *menu,
            inventory(ship.id(), page),
            "Ship fittings",
            ManagedSlots {
                world,
                access: &access,
                controls: &[],
                context: &ctx,
            },
            || {
                let (_, saved) = saved_ship(ship, kind)?;
                let mut slots = vec![None; FITTINGS_SLOTS];
                slots[0] = Some(saved.sail_banner?);
                Some(slots)
            },
        );
    }
    let access = vec![
        Access {
            take: true,
            insert: true
        };
        count
    ];
    notify_open(
        menus.open(
            player,
            *menu,
            inventory(ship.id(), page),
            &hold_title(kind, hold_name(ship, kind).as_deref(), Some((page, pages))),
            ManagedSlots {
                world,
                access: &access,
                controls: &[],
                context: &ctx,
            },
            || Hold::load(ship, page, count)?.encode_slots(),
        ),
        || {
            use moddedmc_api::native_screen::{Layout, Role, Slot, State, Texture, TextureRegion};

            let slots: Vec<_> = (0..count)
                .map(|index| Slot {
                    index: index as u8,
                    role: Role::Storage,
                    x: 8 + (index % 9) as u16 * 18,
                    y: 18 + (index / 9) as u16 * 18,
                })
                .collect();
            let seam = 17 + count.div_ceil(9) as u16 * 18;
            let inventory_y = seam + 14;
            screens.show_textured(
                player,
                *menu,
                inventory(ship.id(), page),
                Layout {
                    width: 176,
                    height: seam + 96,
                    inventory: [8, inventory_y, inventory_y + 58],
                    slots: &slots,
                },
                State::default(),
                Texture {
                    resource: "smallships:textures/gui/ship_inventory.png",
                    width: 256,
                    height: 256,
                    status_y: 17,
                    regions: &[
                        TextureRegion {
                            x: 0,
                            y: 0,
                            u: 0,
                            v: 0,
                            width: 176,
                            height: seam,
                        },
                        TextureRegion {
                            x: 0,
                            y: seam,
                            u: 0,
                            v: 126,
                            width: 176,
                            height: 96,
                        },
                    ],
                },
            );

            // ContainerShip.java:138-142 emits CONTAINER_OPEN at the hull,
            // attributed to the player who opened its inventory.
            if let (Some(api), Some(view)) = (API.get(), ship.view()) {
                player.with_entity_context(|world, rider| {
                    api.effects.emit_game_event(
                        world,
                        "minecraft:container_open",
                        view.position,
                        Some(rider.id()),
                    );
                    alert_piglins(api, world, rider);
                });
            }
        },
    )
}

// ContainerShip.java:142 calls PiglinAi.angerNearbyPiglins(player, true).
// Pumpkin uses goal targets instead of vanilla's anger brain memory.
fn alert_piglins(api: &crate::Interfaces, world: World<'_>, rider: Entity<'_>) {
    if !matches!(api.mobs.game_mode(rider), Some(0 | 2)) {
        return;
    }
    let Some(body) = rider.body() else { return };
    let min = body.min.map(|v| v - 16.);
    let max = body.max.map(|v| v + 16.);
    for id in api.entities.entities_matching(
        world,
        min,
        max,
        rider.id(),
        moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
    ) {
        api.entities.with_entity(world, id, |piglin| {
            if matches!(piglin.type_id(), "minecraft:piglin" | "piglin")
                && piglin.flags() & moddedmc_api::abi::ENTITY_ALIVE != 0
                && api.mob_ai.target(piglin).is_none()
                && api.mob_ai.can_see(piglin, rider)
            {
                api.mob_ai.set_target(world, piglin, Some(rider.id()));
            }
        });
    }
}

fn notify_open(opened: bool, notify: impl FnOnce()) -> bool {
    if opened {
        notify();
    }
    opened
}

pub fn choose(
    player: &Player<'_>,
    world: World<'_>,
    ship: Entity<'_>,
    uuid: [u8; 16],
    kind: usize,
) -> bool {
    let Some((pages, _)) = saved_layout(ship, kind) else {
        return false;
    };
    if !identity(ship, uuid, kind) {
        return false;
    }
    let has_banner = saved_ship(ship, kind).is_some_and(|(_, ship)| ship.sail_banner.is_some());
    if pages == 1 && !has_banner {
        return open(player, world, ship, uuid, kind, 0);
    }
    let uuid_text = uuid
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    player.show_menu(&Menu {
        title: hold_title(kind, hold_name(ship, kind).as_deref(), None),
        body: if has_banner {
            "Choose a cargo page or view installed fittings".into()
        } else {
            "Choose a cargo page".into()
        },
        buttons: (0..pages)
            .map(|page| (page, format!("Page {}", page + 1)))
            .chain(has_banner.then(|| (FITTINGS_PAGE, "Ship fittings".into())))
            .map(|(page, label)| MenuButton {
                label,
                tooltip: String::new(),
                action: format!("smallships:hold/{}/{uuid_text}/{kind}/{page}", ship.id()),
            })
            .collect(),
    });
    true
}

pub fn click(player: Player<'_>, action: &str) {
    let Some(path) = action.strip_prefix("smallships:hold/") else {
        return;
    };
    let parts: Vec<_> = path.split('/').collect();
    let [id, uuid, kind, page] = parts.as_slice() else {
        return;
    };
    let (Ok(id), Ok(kind), Ok(page)) = (
        id.parse::<i32>(),
        kind.parse::<usize>(),
        page.parse::<usize>(),
    ) else {
        return;
    };
    if uuid.len() != 32 || !uuid.is_ascii() {
        return;
    }
    let mut bytes = [0; 16];
    for (i, byte) in bytes.iter_mut().enumerate() {
        let Ok(value) = u8::from_str_radix(&uuid[i * 2..i * 2 + 2], 16) else {
            return;
        };
        *byte = value;
    }
    let Some(api) = API.get() else { return };
    player.with_entity_context(|world, rider| {
        api.entities.with_entity(world, id, |ship| {
            if nearby(rider, ship) {
                open(&player, world, ship, bytes, kind, page);
            }
        });
    });
}

pub(crate) fn open_ground(
    player: &Player<'_>,
    world: World<'_>,
    actor: Entity<'_>,
    uuid: [u8; 16],
) -> bool {
    let (Some(menus), Some(menu)) = (MENUS.get(), MENU.get()) else {
        return false;
    };
    let opened = menus.open(
        player,
        *menu,
        actor.id() as u64,
        "Ground Cannon",
        ManagedSlots {
            world,
            access: &crate::ground_cannon::SLOTS,
            controls: &[],
            context: &uuid,
        },
        || {
            let mut stacks = vec![None; crate::ground_cannon::SLOTS.len()];
            stacks[0] = crate::ground_cannon::inventory(actor);
            Some(stacks)
        },
    );
    notify_open(opened, || {
        use moddedmc_api::native_screen::{Layout, Role, Slot, State, Texture, TextureRegion};

        let Some(screens) = SCREENS.get() else {
            return;
        };
        let slots: Vec<_> = crate::ground_cannon::SLOTS
            .iter()
            .enumerate()
            .map(|(index, access)| Slot {
                index: index as u8,
                role: if access.insert {
                    Role::Storage
                } else {
                    Role::Display
                },
                x: 8 + (index % 3) as u16 * 18,
                y: 17 + (index / 3) as u16 * 18,
            })
            .collect();
        screens.show_textured(
            player,
            *menu,
            actor.id() as u64,
            Layout {
                width: 176,
                height: 166,
                inventory: [8, 84, 142],
                slots: &slots,
            },
            State::default(),
            Texture {
                resource: "smallships:textures/gui/cannon_inventory.png",
                width: 256,
                height: 256,
                status_y: 72,
                regions: &[TextureRegion {
                    x: 0,
                    y: 0,
                    u: 0,
                    v: 0,
                    width: 176,
                    height: 166,
                }],
            },
        );
    })
}

fn valid(view: Validity<'_>) -> bool {
    if view.context.len() == 16 {
        return crate::ground_cannon::valid(view);
    }
    let (Some(api), Some((uuid, kind, page, _))) = (API.get(), decode(view.context)) else {
        return false;
    };
    let id = view.inventory as i32;
    if view.inventory != inventory(id, page) {
        return false;
    }
    view.player
        .with_entity_context(|world, rider| {
            world.id() == view.world.id()
                && api.entities.with_entity(world, id, |ship| {
                    identity(ship, uuid, kind)
                        && saved_layout(ship, kind).is_some_and(|(pages, count)| {
                            context(uuid, kind, page, pages * count) == view.context
                        })
                        && nearby(rider, ship)
                        && !crate::dockyard::working(world, ship)
                }) == Some(true)
        })
        .unwrap_or(false)
}

fn accepts(ctx: &[u8], slot: u8, _: &[u8]) -> bool {
    if ctx.len() == 16 {
        return slot == 0;
    }
    decode(ctx)
        .is_some_and(|(_, _, page, count)| page != FITTINGS_PAGE && usize::from(slot) < count)
}

fn route(ctx: &[u8], _: &[u8]) -> u64 {
    if ctx.len() == 16 {
        return crate::ground_cannon::ROUTE;
    }
    decode(ctx)
        .filter(|(_, _, page, _)| *page != FITTINGS_PAGE)
        .map_or(MENU_ROUTE_PLAYER_FALLBACK, |(_, _, _, count)| {
            ((1u64 << count) - 1) | MENU_ROUTE_PLAYER_FALLBACK
        })
}

fn changed(mut event: ManagedChange<'_>) {
    if event.context.len() == 16 {
        let _ = crate::ground_cannon::changed(event);
        return;
    }
    let (Some(api), Some(transactions), Some((uuid, kind, page, count))) =
        (API.get(), TRANSACTIONS.get(), decode(event.context))
    else {
        return;
    };
    let id = event.change.inventory as i32;
    if event.change.inventory != inventory(id, page)
        || event.change.slots().len() != count
        || event.change.overflow().len() != 0
    {
        return;
    }
    let Some(slots) = event
        .change
        .slots()
        .map(|slot| {
            slot.map_or_else(
                || Some(Stack::new()),
                |bytes| fastnbt::from_bytes(bytes).ok(),
            )
        })
        .collect::<Option<Vec<Stack>>>()
    else {
        return;
    };
    let hold = Hold { slots };
    let Some(before) = event.change.before_slots().and_then(|slots| {
        slots
            .map(|slot| {
                slot.map_or_else(
                    || Some(Stack::new()),
                    |bytes| fastnbt::from_bytes(bytes).ok(),
                )
            })
            .collect::<Option<Vec<Stack>>>()
    }) else {
        return;
    };
    let fill = hold.fill();
    let Ok(bytes) = fastnbt::to_bytes(&hold) else {
        return;
    };
    let world = event.change.world;
    let Some(rider) = api.mobs.by_uuid(world, &event.change.player_uuid) else {
        return;
    };
    let lock = if page == FITTINGS_PAGE {
        &SHIP_ACTION_LOCK
    } else {
        &CARGO_LOCK
    };
    let _guard = lock.lock().unwrap();
    api.entities.with_entity(world, id, |ship| {
        if !identity(ship, uuid, kind)
            || !saved_layout(ship, kind).is_some_and(|(pages, count)| {
                context(uuid, kind, page, pages * count) == event.context
            })
            || crate::dockyard::working(world, ship)
            || api
                .entities
                .with_entity(world, rider, |rider| nearby(rider, ship))
                != Some(true)
        {
            return;
        }
        if page == FITTINGS_PAGE {
            let Some((expected, mut saved)) = saved_ship(ship, kind) else {
                return;
            };
            if !detach_sail_banner(&mut saved, &before, &hold.slots) {
                return;
            }
            let Ok(replacement) = serde_json::to_vec(&saved) else {
                return;
            };
            event.commit_external(|| {
                transactions.compare(
                    world,
                    ship,
                    uuid,
                    None,
                    &[],
                    Some(PayloadEdit {
                        expected: &expected,
                        replacement: &replacement,
                    }),
                    &[],
                )
            });
            return;
        }
        let key = key(page);
        let expected = ship.data(&key);
        if !Hold::matches_page(expected.as_deref(), &before, count) {
            return;
        }
        // The host attaches the trial player inventory and cursor to this actor CAS.
        // Leave its direct player participant empty so both images share one journal decision.
        if event.commit_external(|| {
            transactions.compare(
                world,
                ship,
                uuid,
                None,
                &[],
                None,
                &[DataEdit {
                    key: &key,
                    expected: expected.as_deref(),
                    replacement: Some(&bytes),
                }],
            )
        }) && let Some(live) = LIVE
            .lock()
            .unwrap()
            .get_mut(&id)
            .filter(|live| live.uuid == uuid)
            && let Some(value) = live.cargo_fills.get_mut(page)
        {
            *value = fill;
        }
    });
}

// ServerboundShipDetachPacket removes a fitting through the open ship
// inventory. Compare the whole stack so a stale view cannot take its replacement.
fn detach_sail_banner(ship: &mut Ship, before: &[Stack], after: &[Stack]) -> bool {
    let Some(banner) = ship
        .sail_banner
        .as_deref()
        .and_then(|bytes| fastnbt::from_bytes::<Stack>(bytes).ok())
    else {
        return false;
    };
    if before.len() != FITTINGS_SLOTS
        || after.len() != FITTINGS_SLOTS
        || before[0] != banner
        || before[1..].iter().any(|slot| !slot.is_empty())
        || after.iter().any(|slot| !slot.is_empty())
    {
        return false;
    }
    ship.sail_banner = None;
    true
}

pub fn drop_contents(world: World<'_>, ship: Entity<'_>, kind: usize) {
    let (Some(stacks), Some((pages, count)), Some(view)) =
        (STACKS.get(), saved_layout(ship, kind), ship.view())
    else {
        return;
    };
    let _guard = CARGO_LOCK.lock().unwrap();
    for page in 0..pages {
        let Some(hold) = Hold::load(ship, page, count) else {
            continue;
        };
        let Some(slots) = hold.encode_slots() else {
            continue;
        };
        for bytes in slots.into_iter().flatten() {
            stacks.spawn(world, view.position, [0., 0.1, 0.], &bytes);
        }
    }
}

pub(crate) fn wreck_stacks(data: &Stack, kind: usize) -> Option<Vec<Vec<u8>>> {
    let (pages, count) = match data.get(LAYOUT_KEY) {
        None => layout(kind)?,
        Some(Value::Compound(layout)) => {
            let Value::Int(total) = layout.get("total")? else {
                return None;
            };
            capacity_layout(usize::try_from(*total).ok()?)?
        }
        Some(_) => return None,
    };
    let mut result = Vec::new();
    for page in 0..pages {
        let Some(saved) = data.get(&key(page)) else {
            continue;
        };
        let hold = Hold::decode(Some(&fastnbt::to_bytes(saved).ok()?), count)?;
        result.extend(hold.encode_slots()?.into_iter().flatten());
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cargo_titles_preserve_ship_names_and_page_numbers() {
        assert_eq!(hold_title(0, Some("Dawn"), None), "Dawn hold");
        assert_eq!(hold_title(0, Some("Dawn"), Some((1, 2))), "Dawn hold (2/2)");
        assert_eq!(hold_title(0, None, Some((0, 2))), "Cog hold (1/2)");
        assert_eq!(
            hold_title(0, Some(&"é".repeat(128)), Some((0, 2))),
            "Cog hold (1/2)"
        );
    }

    #[test]
    fn fittings_detach_only_the_exact_saved_sail_banner() {
        let mut ship = Ship::new(0, 0, 0.).unwrap();
        let banner = |name: &str| {
            Stack::from([
                ("id".into(), Value::String("minecraft:white_banner".into())),
                ("count".into(), Value::Int(1)),
                (
                    "components".into(),
                    Value::Compound(Stack::from([(
                        "minecraft:custom_name".into(),
                        Value::String(name.into()),
                    )])),
                ),
            ])
        };
        ship.staff_banner = Some(fastnbt::to_bytes(&banner("Staff")).unwrap());
        ship.sail_banner = Some(fastnbt::to_bytes(&banner("Sail")).unwrap());
        let mut before = vec![Stack::new(); FITTINGS_SLOTS];
        let empty = before.clone();
        before[0] = banner("Old sail");
        assert!(!detach_sail_banner(&mut ship, &before, &empty));
        before[0] = banner("Sail");
        assert!(!detach_sail_banner(&mut ship, &before, &before));
        assert!(detach_sail_banner(&mut ship, &before, &empty));
        assert!(ship.staff_banner.is_some());
        assert!(!detach_sail_banner(&mut ship, &before, &empty));
        let ctx = context([1; 16], 0, FITTINGS_PAGE, 108);
        assert_eq!(
            decode(&ctx),
            Some(([1; 16], 0, FITTINGS_PAGE, FITTINGS_SLOTS))
        );
        assert!(!accepts(&ctx, 0, b""));
    }

    #[test]
    fn cargo_open_event_requires_a_successful_inventory_open() {
        let mut events = 0;
        assert!(!notify_open(false, || events += 1));
        assert_eq!(events, 0);
        assert!(notify_open(true, || events += 1));
        assert_eq!(events, 1);
    }

    #[test]
    fn cargo_fill_truncates_once_across_the_whole_hold() {
        assert_eq!(fill_fraction(&[0.019, 0.021]), 0.02);
        assert_eq!(fill_fraction(&[0.019, 0.]), 0.);
        assert_eq!(fill_fraction(&[1., 1., 1., 1.]), 1.);
        assert_eq!(fill_fraction(&[0.509]), 0.5);
    }
    #[test]
    fn released_hold_sizes_and_context_validation() {
        for (kind, total) in [108, 162, 54, 135, 54, 81, 216].into_iter().enumerate() {
            let (pages, count) = layout(kind).unwrap();
            assert_eq!(pages * count, total);
            assert!(count <= 54 && count % 9 == 0);
            assert!(decode(&context([7; 16], kind, pages, total)).is_none());
            assert_eq!(
                decode(&context([7; 16], kind, pages - 1, total)),
                Some(([7; 16], kind, pages - 1, count))
            );
        }
    }

    #[test]
    fn resize_never_discards_occupied_tail_slots() {
        let mut slots = vec![Stack::new(); 54];
        slots[50].insert("id".into(), Value::String("minecraft:diamond".into()));
        assert!(resized_slots(slots.clone(), 27).is_none());
        let expanded = resized_slots(slots.clone(), 108).unwrap();
        assert_eq!(expanded[..54], slots);
        assert!(expanded[54..].iter().all(Stack::is_empty));
        slots[50].clear();
        assert_eq!(resized_slots(slots, 27).unwrap().len(), 27);
        assert!(capacity_layout(423).is_none());
    }
    #[test]
    fn hold_round_trip_preserves_components_and_empty_slots() {
        let mut slots = vec![Stack::new(); 54];
        slots[13] = HashMap::from([
            ("id".into(), Value::String("minecraft:diamond".into())),
            ("count".into(), Value::Int(7)),
            (
                "components".into(),
                Value::Compound(HashMap::from([(
                    "minecraft:custom_name".into(),
                    Value::String("Cargo".into()),
                )])),
            ),
        ]);
        let expected = slots.clone();
        let restored: Hold =
            fastnbt::from_bytes(&fastnbt::to_bytes(&Hold { slots }).unwrap()).unwrap();
        assert_eq!(restored.slots, expected);
        assert!(restored.encode_slots().unwrap()[12].is_none());
    }

    #[test]
    fn stale_or_malformed_page_cannot_authorize_a_menu_write() {
        let mut before = vec![Stack::new(); 9];
        assert!(Hold::matches_page(None, &before, 9));
        before[0].insert("id".into(), Value::String("minecraft:diamond".into()));
        before[0].insert("count".into(), Value::Int(3));
        assert!(!Hold::matches_page(None, &before, 9));
        let saved = fastnbt::to_bytes(&Hold {
            slots: before.clone(),
        })
        .unwrap();
        assert!(Hold::matches_page(Some(&saved), &before, 9));
        before[0].insert("count".into(), Value::Int(2));
        assert!(!Hold::matches_page(Some(&saved), &before, 9));
        assert!(!Hold::matches_page(Some(b"invalid"), &before, 9));
        assert!(!Hold::matches_page(Some(&saved), &before[..8], 9));
    }
}
