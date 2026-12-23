//! The crafting table, remote and their expanded forms share a 3x3 matrix
//! of real items. Each player owns a saved grid until their menu
//! returns its contents. SlotCraftingNetwork refills empty cells after a paid craft.

use crate::{
    Listing, OPERATIONS, RUNTIME, Runtime, SESSION_TTL, accessible, comparator, inventory, live,
    max_stack,
    panel::{Button, button},
    preferences::{FOCUS_TAG, Owner, SYNC_TAG, Setting},
    release_layouts as sizes, remote, search,
    stack::{Request, Stack},
};
use fastnbt::{ByteArray, Value};
use moddedmc_api::{
    InterfaceUnavailable, Player, Pos, RegistrationError, Registry, block_output,
    content::World,
    entities::{self, Entities, EntitiesExtension},
    inventory_menu::{
        self, Access, Action, CloseInputs, Control, GhostClick, GhostClickKind, Managed,
        ManagedCatalogue, ManagedChange, ManagedSlots, MenuKind, ResultActions, ReturnSlot,
        Validity,
    },
    managed_recipe_transfer,
    mobs::{self, Mobs},
    player_transactions::{self, ArchiveEdit, ArchiveTransfers, SlotEdit, StackEdit},
    saved_data::{self, Key},
};
use std::collections::{BTreeMap, HashMap};
use std::sync::{
    Arc, LazyLock, Mutex, OnceLock,
    atomic::{AtomicBool, Ordering},
};

mod transfer;

const SLOTS: usize = 54;
const LIST: usize = 27;
// The six-row vanilla fallback pages the expanded list through every free
// slot, including the standard table's mode toggle. The matrix stays put.
const EXTRA: [usize; 11] = [31, 32, 33, 34, 35, 40, 42, 43, 44, 51, 52];

fn catalogue_slots(expanded: bool, search_controls: bool) -> impl Iterator<Item = usize> {
    (0..LIST).chain(
        EXTRA
            .into_iter()
            .filter(move |&slot| expanded && (!search_controls || slot < FOCUS_SLOT)),
    )
}
pub(super) const MATRIX: [usize; 9] = [28, 29, 30, 37, 38, 39, 46, 47, 48];
pub(super) const CLEAR_SLOT: usize = 27;
pub(super) const RESULT_SLOT: usize = 41;
pub(super) const FULL_STACK_SLOT: usize = 43;
// Paging and sorting keep the catalogue's slots.
pub(super) const PREVIOUS_SLOT: usize = 45;
pub(super) const SORT_SLOT: usize = 49;
pub(super) const DIRECTION_SLOT: usize = 50;
pub(super) const FOCUS_SLOT: usize = 51;
pub(super) const SYNC_SLOT: usize = 52;
pub(super) const NEXT_SLOT: usize = 53;
const TAG_PREVIOUS: u64 = 1000;
const TAG_NEXT: u64 = 1001;
const TAG_RESULT: u64 = 4000;
const TAG_FULL_STACK: u64 = 4001;
const TAG_CLEAR: u64 = 4002;
/// TileRequest.NBT_FULLSTACK, `StorageNetworkMod.MODID + "fullstack"`.
const NBT_FULLSTACK: &str = "storagenetworkfullstack";
/// Player inventory: 0-35 main, 36-39 armor, 40 offhand.
const MAIN: usize = 36;
const OFFHAND: usize = 40;

#[derive(Clone, Copy)]
struct Api {
    managed: Managed,
    entities: Entities,
    kind: MenuKind,
    archive: ArchiveTransfers,
    checked: saved_data::CheckedSavedData,
    catalogue: ManagedCatalogue,
    key: Key,
    mobs: Mobs,
    returning: ReturnSlot,
    results: ResultActions,
    transfers: managed_recipe_transfer::Transfers,
}
static API: OnceLock<Api> = OnceLock::new();

#[derive(Clone)]
struct Grid {
    owner: String,
    uuid: [u8; 16],
    dimension: String,
    site: Pos,
    remote: Option<remote::Remote>,
    expanded: bool,
    // The host fixes the control and sample masks on open, even if a later
    // oversized panel frame has to return to the searchable chest.
    search_controls: bool,
    identity: (u64, u32),
    page: search::Page,
    visible: Arc<[Request]>,
    preview: Option<Stack>,
    selected_recipe: Option<String>,
    shown: Cells,
    pending_craft: Option<CraftAction>,
    created: u64,
}

/// Open crafting views by their stable per-player inventory id.
static GRIDS: LazyLock<Mutex<HashMap<u64, Grid>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
/// Views whose result slot must follow a matrix edit, shown on the next tick.
static REFRESH: Mutex<Vec<u64>> = Mutex::new(Vec::new());
static HAS_REFRESH: AtomicBool = AtomicBool::new(false);

pub fn require() -> Result<(), InterfaceUnavailable> {
    let managed = inventory_menu::require_managed()?;
    managed.require_return()?;
    managed.require_ground_returns()?;
    managed.require_open_view()?;
    entities::require()?.require_extension(EntitiesExtension::GlobalLookup)?;
    inventory_menu::require_return_slot()?;
    inventory_menu::require_before_slots()?;
    inventory_menu::require_result_actions()?;
    player_transactions::require_archive_transfers()?;
    saved_data::require()?;
    mobs::require()?;
    saved_data::require_checked()?;
    inventory_menu::require_managed_catalogue()?;
    managed_recipe_transfer::require()?;
    let crafting = moddedmc_api::crafting::require()?;
    crafting.require_match_placement()?;
    crafting.require_selected_placement()?;
    Ok(())
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let unavailable = |_| RegistrationError::InvalidDefinition;
    let key = saved_data::require()
        .map_err(unavailable)?
        .register(registry, "crafting_grids")?;
    let managed = inventory_menu::require_managed().map_err(unavailable)?;
    let kind = managed.register(
        registry,
        changed,
        action,
        valid,
        accepts,
        crate::holder_menu::route,
    )?;
    API.set(Api {
        managed,
        kind,
        entities: entities::require().map_err(unavailable)?,
        archive: player_transactions::require_archive_transfers().map_err(unavailable)?,
        checked: saved_data::require_checked().map_err(unavailable)?,
        catalogue: inventory_menu::require_managed_catalogue().map_err(unavailable)?,
        key,
        mobs: mobs::require().map_err(unavailable)?,
        returning: inventory_menu::require_return_slot().map_err(unavailable)?,
        results: inventory_menu::require_result_actions().map_err(unavailable)?,
        transfers: managed_recipe_transfer::require().map_err(unavailable)?,
    })
    .map_err(|_| RegistrationError::DuplicateId)
}

pub(super) fn managed() -> Option<(Managed, MenuKind)> {
    API.get().map(|api| (api.managed, api.kind))
}

fn inventory_id(uuid: [u8; 16]) -> u64 {
    let id = u128::from_be_bytes(uuid);
    // A private top byte keeps these apart from the stock menu session ids.
    (((id >> 64) as u64 ^ id as u64) & 0x00FF_FFFF_FFFF_FFFF) | (0x47 << 56)
}

fn uuid_key(uuid: [u8; 16]) -> String {
    format!("{:032x}", u128::from_be_bytes(uuid))
}

fn access() -> [Access; SLOTS] {
    let mut access = [Access {
        take: false,
        insert: false,
    }; SLOTS];
    for slot in MATRIX {
        access[slot] = Access {
            take: true,
            insert: true,
        };
    }
    access
}

fn return_mask() -> u64 {
    MATRIX.iter().fold(0, |mask, slot| mask | (1 << slot))
}

// ---- Archive: every player's matrix and Crafting Remote craft mode ----

type Cells = [Option<Vec<u8>>; 9];

#[derive(Default, Clone)]
struct Archive {
    grids: BTreeMap<String, Cells>,
    remote_full_stack: BTreeMap<String, bool>,
}

impl Archive {
    fn decode(bytes: Option<&[u8]>) -> Option<Self> {
        let Some(bytes) = bytes else {
            return Some(Self::default());
        };
        let root: HashMap<String, Value> = fastnbt::from_bytes(bytes).ok()?;
        let mut archive = Self::default();
        if let Some(grids) = root.get("Grids") {
            let Value::Compound(grids) = grids else {
                return None;
            };
            for (owner, cells) in grids {
                let Value::List(cells) = cells else {
                    return None;
                };
                if cells.len() != 9 {
                    return None;
                }
                let mut grid = Cells::default();
                for (cell, value) in grid.iter_mut().zip(cells) {
                    let Value::ByteArray(bytes) = value else {
                        return None;
                    };
                    let bytes: Vec<u8> = bytes.iter().map(|b| *b as u8).collect();
                    if !bytes.is_empty() {
                        Stack::parse(&bytes)?;
                        *cell = Some(bytes);
                    }
                }
                archive.grids.insert(owner.clone(), grid);
            }
        }
        if let Some(modes) = root.get("RemoteFullStack") {
            let Value::Compound(modes) = modes else {
                return None;
            };
            for (owner, mode) in modes {
                let Value::Byte(mode) = mode else {
                    return None;
                };
                archive.remote_full_stack.insert(owner.clone(), *mode != 0);
            }
        }
        Some(archive)
    }

    fn encode(&self) -> Option<Vec<u8>> {
        let grids = self
            .grids
            .iter()
            .filter(|(_, cells)| cells.iter().any(Option::is_some))
            .map(|(owner, cells)| {
                let list = cells
                    .iter()
                    .map(|cell| {
                        let bytes = cell.as_deref().unwrap_or_default();
                        Value::ByteArray(ByteArray::new(bytes.iter().map(|b| *b as i8).collect()))
                    })
                    .collect();
                (owner.clone(), Value::List(list))
            })
            .collect();
        let modes = self
            .remote_full_stack
            .iter()
            .map(|(owner, mode)| (owner.clone(), Value::Byte(i8::from(*mode))))
            .collect();
        fastnbt::to_bytes(&HashMap::from([
            ("Grids".to_string(), Value::Compound(grids)),
            ("RemoteFullStack".to_string(), Value::Compound(modes)),
        ]))
        .ok()
    }

    fn cells(&self, uuid: [u8; 16]) -> Cells {
        self.grids.get(&uuid_key(uuid)).cloned().unwrap_or_default()
    }
}

/// The current archive bytes (None when never written) and their decoded value.
fn read(api: Api, world: World<'_>) -> Option<(Option<Vec<u8>>, Archive)> {
    let bytes = api.archive.read(world, api.key)?;
    let archive = Archive::decode(bytes.as_deref())?;
    Some((bytes, archive))
}

/// Saved stacks can come back from the host codec with another compound key order.
pub(super) fn same_stack(a: Option<&[u8]>, b: Option<&[u8]>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a == b
                || fastnbt::from_bytes::<Value>(a)
                    .ok()
                    .zip(fastnbt::from_bytes::<Value>(b).ok())
                    .is_some_and(|(a, b)| a == b)
        }
        _ => false,
    }
}

// ---- Craft mode (TileRequest.fullStackCraft, ItemRemote.isFullStackCraft) ----

fn table_full_stack(world: World<'_>, site: Pos) -> bool {
    world
        .entity_snapshot(site)
        .and_then(|snapshot| fastnbt::from_bytes::<HashMap<String, Value>>(&snapshot.nbt).ok())
        .and_then(|root| match root.get(NBT_FULLSTACK) {
            Some(Value::Byte(value)) => Some(*value != 0),
            _ => None,
        })
        .unwrap_or(true)
}

fn set_table_full_stack(world: World<'_>, site: Pos, value: bool) -> bool {
    let Some(snapshot) = world.entity_snapshot(site) else {
        return false;
    };
    let Ok(mut root) = fastnbt::from_bytes::<HashMap<String, Value>>(&snapshot.nbt) else {
        return false;
    };
    root.insert(NBT_FULLSTACK.into(), Value::Byte(i8::from(value)));
    fastnbt::to_bytes(&root).is_ok_and(|bytes| world.compare_entity(site, &snapshot, &bytes))
}

fn full_stack(world: World<'_>, grid: &Grid, archive: &Archive) -> bool {
    if grid.expanded {
        // Both expanded containers inherit ContainerNetwork.isFullStackCraft.
        true
    } else if let Some(item) = &grid.remote {
        // Keep the previous player setting for old saves until this item acquires its own mode.
        item.full_stack
            .or_else(|| archive.remote_full_stack.get(&uuid_key(grid.uuid)).copied())
            .unwrap_or(true)
    } else {
        table_full_stack(world, grid.site)
    }
}

// ---- View ----

fn parse_cells(cells: &Cells) -> Option<[Option<Stack>; 9]> {
    let mut parsed: [Option<Stack>; 9] = Default::default();
    for (out, cell) in parsed.iter_mut().zip(cells) {
        if let Some(bytes) = cell {
            *out = Some(Stack::parse(bytes)?);
        }
    }
    Some(parsed)
}

fn to_cells(matrix: &[Option<Stack>; 9]) -> Cells {
    std::array::from_fn(|i| matrix[i].as_ref().map(|item| item.raw.clone()))
}

/// Resolve effective remainders by original slot, including modded recipe overrides.
fn recipe(
    api: Runtime,
    world: World<'_>,
    matrix: &[Option<Stack>; 9],
    selected: Option<&str>,
) -> Option<(Stack, [Option<Stack>; 9])> {
    if matrix.iter().all(Option::is_none) {
        return None;
    }
    let input = images(matrix);
    let placed = if let Some(id) = selected {
        let choices = api.crafting.enumerate_recipes(world, 3, 3, &input, 64)?;
        let choice = choices
            .matches
            .iter()
            .find(|recipe| recipe.id.as_deref() == Some(id))?;
        api.crafting
            .match_selected_placement(world, 3, 3, &input, choice)?
    } else {
        api.crafting.match_placement(world, 3, 3, &input)?
    };
    let mut remainders = [const { None }; 9];
    if placed.cells.len() != remainders.len() {
        return None;
    }
    for (slot, cell) in remainders.iter_mut().zip(placed.cells) {
        if let Some(raw) = cell.remainder {
            *slot = Some(Stack::parse(&raw)?);
        }
    }
    Some((Stack::parse(&placed.recipe.result)?, remainders))
}

pub(super) fn control(id: &str, label: &str) -> Option<Vec<u8>> {
    fastnbt::to_bytes(&fastnbt::nbt!({
        "id": id,
        "count": 1i32,
        "components": { "minecraft:custom_name": label }
    }))
    .ok()
}

/// The whole menu image; updates the grid's page and visible entries.
fn image(
    api: Runtime,
    world: World<'_>,
    source: World<'_>,
    grid: &mut Grid,
    cells: &Cells,
    full_stack: bool,
) -> Option<Vec<Option<Vec<u8>>>> {
    let net = grid.network(api, source)?;
    let sorting = grid.remote.as_ref().map_or_else(
        || Listing::block(world, grid.site, grid.owner_kind()),
        |item| item.listing,
    );
    let capacity = catalogue_slots(grid.expanded, grid.search_controls).count();
    let (visible, pages) = grid
        .page
        .load(api, source, &net, sorting, capacity, false)?;
    grid.visible = visible;
    let mut slots = vec![None; SLOTS];
    for (slot, request) in
        catalogue_slots(grid.expanded, grid.search_controls).zip(grid.visible.iter())
    {
        let count = request
            .total
            .min(u64::from(max_stack(api, &request.sample)))
            .min(64) as u32;
        slots[slot] = request.sample.with_count(count);
    }
    if grid.page.index > 0 {
        slots[PREVIOUS_SLOT] = control("minecraft:arrow", "Previous page");
    }
    if grid.page.index + 1 < pages {
        slots[NEXT_SLOT] = control("minecraft:arrow", "Next page");
    }
    sorting.controls(&mut slots, grid.search_controls);
    if !grid.expanded {
        slots[FULL_STACK_SLOT] = if full_stack {
            button(
                "minecraft:chest",
                "Shift-craft a full stack",
                sizes::ICON_SHIFT_DEFAULT,
                Button::Action,
            )
        } else {
            button(
                "minecraft:crafting_table",
                "Shift-craft one result",
                sizes::ICON_SHIFT_SINGLE,
                Button::Action,
            )
        };
    }
    slots[CLEAR_SLOT] = button(
        "minecraft:barrier",
        "Clear grid into network",
        sizes::ICON_CRAFTCLEAR,
        Button::Action,
    );
    for (slot, cell) in MATRIX.iter().zip(cells) {
        slots[*slot] = cell.clone();
    }
    grid.pending_craft = None;
    grid.shown = cells.clone();
    let matrix = parse_cells(cells)?;
    grid.preview = recipe(api, world, &matrix, grid.selected_recipe.as_deref())
        .or_else(|| {
            // A manual edit can change the recipe while the same view stays open.
            grid.selected_recipe.take()?;
            recipe(api, world, &matrix, None)
        })
        .map(|(product, _)| product);
    slots[RESULT_SLOT] = grid.preview.as_ref().map(|item| item.raw.clone());
    Some(slots)
}

/// Every list slot is a control: the view's image changes after it opens, but its
/// controls do not, so an entry that appears later must still be clickable.
fn controls(expanded: bool, search_controls: bool) -> Vec<Control> {
    let mut controls: Vec<Control> = catalogue_slots(expanded, search_controls)
        .map(|slot| Control {
            slot: slot as u8,
            tag: slot as u64,
        })
        .collect();
    controls.extend(
        [
            (PREVIOUS_SLOT, TAG_PREVIOUS),
            (NEXT_SLOT, TAG_NEXT),
            (SORT_SLOT, crate::SORT_NEXT),
            (DIRECTION_SLOT, crate::SORT_DOWN),
            (RESULT_SLOT, TAG_RESULT),
            (CLEAR_SLOT, TAG_CLEAR),
        ]
        .map(|(slot, tag)| Control {
            slot: slot as u8,
            tag,
        }),
    );
    if search_controls {
        controls.extend([
            Control {
                slot: FOCUS_SLOT as u8,
                tag: FOCUS_TAG,
            },
            Control {
                slot: SYNC_SLOT as u8,
                tag: SYNC_TAG,
            },
        ]);
    }
    if !expanded {
        controls.push(Control {
            slot: FULL_STACK_SLOT as u8,
            tag: TAG_FULL_STACK,
        });
    }
    controls
}

/// Both standard and expanded tables and remotes open the crafting view.
pub fn open(
    player: &Player<'_>,
    world: World<'_>,
    site: Pos,
    remote: Option<remote::Remote>,
    expanded: bool,
) -> bool {
    let (Some(api), Some(grid_api)) = (RUNTIME.get().copied(), API.get().copied()) else {
        return false;
    };
    let Some(dimension) = world.dimension_id() else {
        return false;
    };
    let from_remote = remote.is_some();
    if !accessible(player, dimension, site, from_remote) {
        return false;
    }
    let Some(identity) = remote::identity(api, world, site, remote.as_ref()) else {
        return false;
    };
    let Some(uuid) = player
        .with_entity_context(|_, entity| grid_api.mobs.uuid(entity))
        .flatten()
    else {
        return false;
    };
    let id = inventory_id(uuid);
    let shape = if expanded {
        crate::panel::Shape::Expanded
    } else {
        crate::panel::Shape::Normal
    }
    .enabled(player);
    let search_controls = !expanded || shape.is_some();
    let mut grid = Grid {
        owner: player.name().into(),
        uuid,
        dimension: dimension.into(),
        site,
        remote,
        expanded,
        search_controls,
        identity,
        page: search::Page {
            shape,
            ..Default::default()
        },
        visible: Arc::default(),
        preview: None,
        selected_recipe: None,
        shown: Cells::default(),
        pending_craft: None,
        created: moddedmc_api::tick_count(),
    };
    let image = {
        let Some((_, archive)) = read(grid_api, world) else {
            return false;
        };
        let full_stack = full_stack(world, &grid, &archive);
        image(
            api,
            world,
            world,
            &mut grid,
            &archive.cells(uuid),
            full_stack,
        )
    };
    let Some(image) = image else {
        return false;
    };
    let controls = controls(expanded, search_controls);
    let visible = Arc::clone(&grid.visible);
    if let Ok(mut grids) = GRIDS.lock() {
        let now = moddedmc_api::tick_count();
        grids.retain(|_, other| now.saturating_sub(other.created) < SESSION_TTL);
        grids.insert(id, grid);
    }
    let opened = grid_api.managed.open_with_close(
        player,
        grid_api.kind,
        id,
        match (from_remote, expanded) {
            (true, true) => "Expanded Remote",
            (true, false) => "Crafting Remote",
            (false, true) => "Expanded Request Table",
            (false, false) => "Network Crafting Table",
        },
        ManagedSlots {
            world,
            access: &access(),
            controls: &controls,
            context: &id.to_le_bytes(),
        },
        &[0; SLOTS],
        if from_remote {
            CloseInputs::Ground(return_mask())
        } else {
            CloseInputs::Inventory(return_mask())
        },
        || Some(image),
    );
    if opened {
        let ready = grid_api
            .results
            .allow(player, grid_api.kind, id, 1 << RESULT_SLOT)
            && grid_api.catalogue.allow(
                player,
                grid_api.kind,
                id,
                catalogue_slots(expanded, search_controls).fold(0, |mask, slot| mask | (1 << slot)),
                return_mask(),
                true,
            );
        if ready {
            search::attach(player, grid_api.kind, id, "");
            if shape.is_some_and(|shape| !shape.show(player, grid_api.kind, id, &visible)) {
                fallback(world, id);
            }
            grid_api
                .transfers
                .attach(player, grid_api.kind, id, transfer::submit);
            if from_remote {
                queue(id);
            }
        }
        return ready;
    }
    if let Ok(mut grids) = GRIDS.lock() {
        grids.remove(&id);
    }
    false
}

fn session(context: &[u8]) -> Option<(u64, Grid)> {
    let id = u64::from_le_bytes(context.try_into().ok()?);
    let grid = GRIDS.lock().ok()?.get(&id).cloned()?;
    Some((id, grid))
}

impl Grid {
    fn source_dimension(&self) -> &str {
        self.remote
            .as_ref()
            .map_or(self.dimension.as_str(), |remote| {
                remote.target.dimension.as_str()
            })
    }

    fn owner_kind(&self) -> Owner {
        if self.expanded {
            Owner::Inventory
        } else {
            Owner::Table
        }
    }

    fn network(&self, api: Runtime, world: World<'_>) -> Option<crate::Network> {
        Some(
            remote::network(
                api,
                world,
                self.site,
                self.remote.as_ref(),
                Some(self.identity),
                false,
            )?
            .0,
        )
    }

    fn change_remote(&self, ctx: &Action<'_>, setting: Setting) -> Option<()> {
        let updated = self.remote.as_ref()?.change(&ctx.player, setting)?;
        let mut grids = GRIDS.lock().ok()?;
        grids.get_mut(&ctx.inventory)?.remote = Some(updated);
        Some(())
    }
}

/// The view's block, or the root a remote names, is still the one it opened.
fn still_valid(api: Runtime, player: &Player<'_>, world: World<'_>, grid: &Grid) -> bool {
    grid.owner == player.name()
        && moddedmc_api::tick_count().saturating_sub(grid.created) < SESSION_TTL
        && world.dimension_id() == Some(grid.dimension.as_str())
        && accessible(player, &grid.dimension, grid.site, grid.remote.is_some())
        && remote::identity(api, world, grid.site, grid.remote.as_ref()) == Some(grid.identity)
}

fn valid(validity: Validity<'_>) -> bool {
    if validity.context.is_empty() || validity.context.len() == crate::MENU_SLOTS * 8 {
        return crate::catalogue_valid(validity);
    }
    if crate::holder_menu::is_view(validity.context) {
        return crate::holder_menu::valid(validity);
    }
    let Some(api) = RUNTIME.get().copied() else {
        return false;
    };
    session(validity.context).is_some_and(|(id, grid)| {
        id == validity.inventory && still_valid(api, &validity.player, validity.world, &grid)
    })
}

fn accepts(context: &[u8], slot: u8, bytes: &[u8]) -> bool {
    if crate::holder_menu::is_view(context) {
        return crate::holder_menu::accepts(context, slot, bytes);
    }
    session(context).is_some()
        && MATRIX.contains(&usize::from(slot))
        && Stack::parse(bytes).is_some()
}

/// A matrix edit by the player, including the return of a cell when the menu closes.
fn changed(mut event: ManagedChange<'_>) {
    if crate::holder_menu::is_view(event.context) {
        return crate::holder_menu::changed(event);
    }
    let Some(grid_api) = API.get().copied() else {
        return;
    };
    let Some((id, grid)) = session(event.context) else {
        return;
    };
    if event.change.inventory != id
        || event.change.player_uuid != grid.uuid
        || event.change.overflow().len() != 0
    {
        return;
    }
    let Some(before) = event
        .change
        .before_slots()
        .map(|slots| slots.collect::<Vec<_>>())
    else {
        return;
    };
    let after: Vec<_> = event.change.slots().collect();
    if before.len() != SLOTS || after.len() != SLOTS {
        return;
    }
    // Only matrix cells hold items; any other difference is not a matrix edit.
    if (0..SLOTS)
        .filter(|slot| !MATRIX.contains(slot))
        .any(|slot| !same_stack(before[slot], after[slot]))
    {
        return;
    }
    let mut cells = Cells::default();
    for (cell, slot) in cells.iter_mut().zip(MATRIX) {
        if let Some(bytes) = after[slot] {
            if Stack::parse(bytes).is_none() {
                return;
            }
            *cell = Some(bytes.to_vec());
        }
    }
    let returning = grid_api.returning.slot(&event);
    let committed = {
        let world = event.change.world;
        let Some((expected, mut archive)) = read(grid_api, world) else {
            return;
        };
        let saved = archive.cells(grid.uuid);
        if !saved
            .iter()
            .zip(MATRIX)
            .all(|(saved, slot)| same_stack(saved.as_deref(), before[slot]))
        {
            None
        } else {
            archive.grids.insert(uuid_key(grid.uuid), cells);
            archive.encode().map(|bytes| {
                event.change.commit_checked(
                    grid_api.checked,
                    block_output::ArchiveEdit {
                        key: grid_api.key,
                        expected: expected.as_deref(),
                        replacement: &bytes,
                    },
                )
            })
        }
    };
    // A closing view returns its cells; it has nothing left to show.
    if returning.is_none() || committed != Some(true) {
        queue(id);
    }
}

#[derive(Clone)]
enum CraftAction {
    Result(bool),
    Clear(Option<(usize, Vec<u8>)>),
    Recipe(transfer::QueuedRecipe),
    Catalogue(CatalogueClick),
}

#[derive(Clone)]
struct CatalogueClick {
    index: Option<usize>,
    player_slot: Option<usize>,
    kind: GhostClickKind,
    button: i32,
    stack: Option<Vec<u8>>,
    cursor: Option<Vec<u8>>,
}

impl CatalogueClick {
    fn capture(ctx: &GhostClick<'_>, index: Option<usize>) -> Option<Self> {
        if ctx
            .stack
            .is_some_and(|raw| raw.len() > moddedmc_api::abi::MAX_STACK_BYTES)
            || ctx
                .cursor
                .is_some_and(|raw| raw.len() > moddedmc_api::abi::MAX_STACK_BYTES)
        {
            return None;
        }
        Some(Self {
            index,
            player_slot: ctx.player_slot,
            kind: ctx.kind,
            button: ctx.button,
            stack: ctx.stack.map(<[u8]>::to_vec),
            cursor: ctx.cursor.map(<[u8]>::to_vec),
        })
    }
}

fn queue_action(id: u64, request: CraftAction) {
    if let Ok(mut grids) = GRIDS.lock()
        && let Some(saved) = grids.get_mut(&id)
        && (!matches!(request, CraftAction::Result(_)) || saved.preview.is_some())
    {
        saved.pending_craft.get_or_insert(request);
    }
    queue(id);
}

fn queue(id: u64) {
    if let Ok(mut pending) = REFRESH.lock()
        && !pending.contains(&id)
    {
        pending.push(id);
        HAS_REFRESH.store(true, Ordering::Release);
    }
}

/// Show the saved matrix, its result and the current network list in queued views.
pub fn tick(world: World<'_>) {
    if !HAS_REFRESH.load(Ordering::Acquire) {
        return;
    }
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let due: Vec<u64> = {
        let Ok(mut pending) = REFRESH.lock() else {
            return;
        };
        let Ok(grids) = GRIDS.lock() else {
            return;
        };
        let mut due = Vec::new();
        pending.retain(|id| match grids.get(id) {
            Some(grid) if grid.source_dimension() == dimension => {
                due.push(*id);
                false
            }
            Some(_) => true,
            None => false,
        });
        HAS_REFRESH.store(!pending.is_empty(), Ordering::Release);
        due
    };
    let Ok(_guard) = OPERATIONS.try_lock() else {
        for id in due {
            queue(id);
        }
        return;
    };
    for id in due {
        update_on_source_tick(world, id);
    }
}

// Provider APIs are admitted only in the serial tick of their actual world.
// The menu, recipe output and cursor still belong to the viewer's live world.
fn update_on_source_tick(source: World<'_>, id: u64) {
    let (Some(api), Some(grid_api)) = (RUNTIME.get().copied(), API.get().copied()) else {
        return;
    };
    let Some((mut grid, pending)) = GRIDS.lock().ok().and_then(|mut grids| {
        let grid = grids.get_mut(&id)?;
        let pending = grid.pending_craft.take();
        Some((grid.clone(), pending))
    }) else {
        return;
    };
    grid_api
        .entities
        .with_entity_uuid(source, grid.uuid, |world, entity| {
            let Some(player) = entity.as_player() else {
                return;
            };
            if !grid_api.managed.is_open(world, grid_api.kind, id)
                || !still_valid(api, &player, world, &grid)
                || grid
                    .remote
                    .as_ref()
                    .is_some_and(|item| !item.present(&player))
            {
                return;
            }
            match pending {
                Some(CraftAction::Result(quick_move)) => {
                    craft(api, grid_api, world, source, &player, &grid, quick_move);
                }
                Some(CraftAction::Clear(selected)) => {
                    if read(grid_api, source).is_some_and(|(_, archive)| {
                        archive
                            .cells(grid.uuid)
                            .iter()
                            .zip(&grid.shown)
                            .all(|(saved, shown)| same_stack(saved.as_deref(), shown.as_deref()))
                    }) && !clear(
                        api,
                        grid_api,
                        source,
                        &grid,
                        selected
                            .as_ref()
                            .map(|(slot, bytes)| (*slot, bytes.as_slice())),
                    ) {
                        player.action_bar("Crafting grid unchanged");
                    }
                }
                Some(CraftAction::Recipe(recipe)) => {
                    transfer::settle(api, grid_api, source, &player, &mut grid, recipe);
                }
                Some(CraftAction::Catalogue(saved)) => {
                    if let Some(net) = grid.network(api, source) {
                        let view_id = id.to_le_bytes();
                        let click = GhostClick {
                            player,
                            world,
                            inventory: id,
                            context: &view_id,
                            kind: saved.kind,
                            slot: None,
                            player_slot: saved.player_slot,
                            button: saved.button,
                            drag_slots: 0,
                            stack: saved.stack.as_deref(),
                            cursor: saved.cursor.as_deref(),
                        };
                        let wanted = saved.index.and_then(|index| grid.visible.get(index));
                        crate::transfer_catalogue(api, source, &net, grid_api.kind, &click, wanted);
                    }
                }
                None => {}
            }
            redraw_from(world, source, id, grid);
        });
}

pub(super) fn search(api: Runtime, world: World<'_>, player: &Player<'_>, id: u64, query: &str) {
    let Some(mut grid) = GRIDS.lock().ok().and_then(|grids| grids.get(&id).cloned()) else {
        return;
    };
    if still_valid(api, player, world, &grid)
        && grid.remote.as_ref().is_none_or(|item| item.present(player))
    {
        grid.page.query = query.into();
        grid.page.index = 0;
        redraw(world, id, grid);
    }
}

fn refresh(world: World<'_>, id: u64) -> bool {
    let Some(grid) = GRIDS.lock().ok().and_then(|grids| grids.get(&id).cloned()) else {
        return false;
    };
    redraw(world, id, grid)
}

fn fallback(world: World<'_>, id: u64) {
    if let Ok(mut grids) = GRIDS.lock()
        && let Some(grid) = grids.get_mut(&id)
    {
        grid.page.shape = None;
        grid.page.index = 0;
    }
    refresh(world, id);
}

fn redraw(world: World<'_>, id: u64, grid: Grid) -> bool {
    if world.dimension_id() != Some(grid.source_dimension()) {
        let Ok(mut views) = GRIDS.lock() else {
            return false;
        };
        views.insert(id, grid);
        drop(views);
        queue(id);
        return true;
    }
    redraw_from(world, world, id, grid)
}

/// `managed.mutate` the whole view in the player's world, with storage from its
/// actual owner. Never put a root-world handle in a Nether menu descriptor.
fn redraw_from(world: World<'_>, source: World<'_>, id: u64, mut grid: Grid) -> bool {
    let (Some(api), Some(grid_api)) = (RUNTIME.get().copied(), API.get().copied()) else {
        return false;
    };
    let Some((bytes, archive)) = read(grid_api, world) else {
        return false;
    };
    let full_stack = full_stack(world, &grid, &archive);
    let cells = archive.cells(grid.uuid);
    let Some(image) = image(api, world, source, &mut grid, &cells, full_stack) else {
        return false;
    };
    let shown = grid_api
        .managed
        .mutate(world, grid_api.kind, id, &access(), &image, || {
            grid_api
                .archive
                .read(world, grid_api.key)
                .is_some_and(|current| current == bytes)
        });
    if shown && let Ok(mut grids) = GRIDS.lock() {
        let uuid = grid.uuid;
        let shape = grid.page.shape;
        let visible = Arc::clone(&grid.visible);
        grids.insert(id, grid);
        drop(grids);
        if let Some(shape) = shape {
            let sent = grid_api
                .entities
                .with_entity_uuid(world, uuid, |_, entity| {
                    entity
                        .as_player()
                        .is_some_and(|player| shape.show(&player, grid_api.kind, id, &visible))
                });
            if sent == Some(false) {
                fallback(world, id);
            }
        }
    }
    shown
}

// ---- Actions ----

fn action(ctx: Action<'_>) {
    let (Some(api), Some(grid_api)) = (RUNTIME.get().copied(), API.get().copied()) else {
        return;
    };
    let Some(grid) = GRIDS
        .lock()
        .ok()
        .and_then(|grids| grids.get(&ctx.inventory).cloned())
    else {
        return;
    };
    if !still_valid(api, &ctx.player, ctx.world, &grid)
        || grid
            .remote
            .as_ref()
            .is_some_and(|item| !item.present(&ctx.player))
    {
        return;
    }
    let Ok(_guard) = OPERATIONS.lock() else {
        return;
    };
    match ctx.tag {
        TAG_PREVIOUS | TAG_NEXT => {
            if let Ok(mut grids) = GRIDS.lock()
                && let Some(saved) = grids.get_mut(&ctx.inventory)
            {
                saved.page.index = if ctx.tag == TAG_PREVIOUS {
                    saved.page.index.saturating_sub(1)
                } else {
                    saved.page.index.saturating_add(1)
                };
            }
        }
        crate::SORT_NEXT | crate::SORT_DOWN | FOCUS_TAG | SYNC_TAG => {
            let Some(setting) = Setting::from_tag(ctx.tag) else {
                return;
            };
            if grid.remote.is_some() {
                if grid.change_remote(&ctx, setting).is_none() {
                    return;
                }
            } else if !setting.change_block(ctx.world, grid.site, grid.identity, grid.owner_kind())
            {
                return;
            }
            if let Ok(mut grids) = GRIDS.lock()
                && let Some(saved) = grids.get_mut(&ctx.inventory)
            {
                saved.page.index = 0;
            }
        }
        TAG_FULL_STACK if !grid.expanded => {
            toggle_full_stack(grid_api, &ctx, &grid);
        }
        TAG_CLEAR => {
            queue_action(ctx.inventory, CraftAction::Clear(None));
            return;
        }
        TAG_RESULT => {
            queue_action(ctx.inventory, CraftAction::Result(ctx.quick_move));
            return;
        }
        _ => return,
    }
    refresh(ctx.world, ctx.inventory);
}

fn toggle_full_stack(grid_api: Api, ctx: &Action<'_>, grid: &Grid) -> bool {
    if grid.remote.is_none() {
        let next = !table_full_stack(ctx.world, grid.site);
        return set_table_full_stack(ctx.world, grid.site, next);
    }
    let Some((_, archive)) = read(grid_api, ctx.world) else {
        return false;
    };
    let next = !full_stack(ctx.world, grid, &archive);
    grid.change_remote(ctx, Setting::FullStack(next)).is_some()
}

/// Commit one archive replacement with optional player slot and cursor edits.
fn commit_archive(
    grid_api: Api,
    player: &Player<'_>,
    expected: Option<&[u8]>,
    replacement: &[u8],
    slots: &[SlotEdit<'_>],
    cursor: Option<StackEdit<'_>>,
) -> bool {
    player
        .with_entity_context(|world, entity| {
            grid_api.archive.compare(
                world,
                entity,
                ArchiveEdit {
                    key: grid_api.key,
                    expected,
                    replacement,
                    slots,
                    selected: None,
                    selected_after: None,
                    cursor,
                    item: None,
                },
            )
        })
        .unwrap_or(false)
}

/// The host has already checked the view and copied the exact clicked sample.
pub fn catalogue_click(ctx: GhostClick<'_>) {
    let Some(api) = RUNTIME.get().copied() else {
        return;
    };
    let Some((id, grid)) = session(ctx.context) else {
        return;
    };
    let Some(slot) = ctx.slot else { return };
    let Ok(_guard) = OPERATIONS.lock() else {
        return;
    };
    if id != ctx.inventory
        || !still_valid(api, &ctx.player, ctx.world, &grid)
        || grid
            .remote
            .as_ref()
            .is_some_and(|item| !item.present(&ctx.player))
    {
        return;
    }
    if let Some(index) = MATRIX.iter().position(|&cell| cell == slot) {
        if ctx.kind != GhostClickKind::QuickMove {
            return;
        }
        let Some(clicked) = ctx.stack else { return };
        if clicked.len() <= moddedmc_api::abi::MAX_STACK_BYTES {
            queue_action(id, CraftAction::Clear(Some((index, clicked.to_vec()))));
        }
        return;
    }
    let index = ctx.panel_cell().or_else(|| {
        catalogue_slots(grid.expanded, grid.search_controls).position(|candidate| candidate == slot)
    });
    if (index.is_some() || ctx.player_slot.is_some())
        && let Some(saved) = CatalogueClick::capture(&ctx, index)
    {
        queue_action(id, CraftAction::Catalogue(saved));
    }
}

fn player_inventory(
    grid_api: Api,
    player: &Player<'_>,
) -> Option<(player_transactions::InventorySnapshot, Vec<Option<Stack>>)> {
    let snapshot = player
        .with_entity_context(|_, entity| grid_api.archive.snapshot(entity))
        .flatten()?;
    let slots: Vec<Option<Stack>> = snapshot
        .slots
        .iter()
        .map(|raw| {
            if raw.is_empty() {
                Some(None)
            } else {
                Stack::parse(raw).map(Some)
            }
        })
        .collect::<Option<_>>()?;
    (slots.len() > OFFHAND).then_some((snapshot, slots))
}

fn images(slots: &[Option<Stack>]) -> Vec<Vec<u8>> {
    slots
        .iter()
        .map(|slot| {
            slot.as_ref()
                .map(|item| item.raw.clone())
                .unwrap_or_default()
        })
        .collect()
}

fn slot_edits<'a>(after: &'a [Vec<u8>], before: &'a [Vec<u8>]) -> Vec<SlotEdit<'a>> {
    after
        .iter()
        .zip(before)
        .enumerate()
        .filter(|(_, (after, before))| after != before)
        .map(|(slot, (after, before))| SlotEdit {
            slot: slot as u32,
            expected: before,
            replacement: after,
        })
        .collect()
}

/// ClearRecipeMessage and quickMoveStack leave refused quantities in the grid.
/// Settle each native slot and the saved grid together, including partial merges.
fn clear(
    api: Runtime,
    grid_api: Api,
    world: World<'_>,
    grid: &Grid,
    selected: Option<(usize, &[u8])>,
) -> bool {
    let Some(net) = grid.network(api, world) else {
        return false;
    };
    let Some((mut bytes, mut archive)) = read(grid_api, world) else {
        return false;
    };
    let mut cells = archive.cells(grid.uuid);
    let owner = uuid_key(grid.uuid);
    let store = live(api, world);
    let mut moved = 0;
    for index in 0..cells.len() {
        if selected.is_some_and(|(slot, expected)| {
            slot != index || !same_stack(cells[index].as_deref(), Some(expected))
        }) {
            continue;
        }
        let Some(item) = cells[index].as_deref().and_then(Stack::parse) else {
            continue;
        };
        moved += inventory::deposit(
            &store,
            &net,
            &item,
            item.count,
            |world, credit, part, before| {
                let remaining = before - credit.count();
                let mut next = cells.clone();
                next[index] = if remaining == 0 {
                    None
                } else {
                    let Some(rest) = item.with_count(remaining) else {
                        return false;
                    };
                    Some(rest)
                };
                archive.grids.insert(owner.clone(), next.clone());
                let Some(replacement) = archive.encode() else {
                    return false;
                };
                let edit = block_output::ArchiveEdit {
                    key: grid_api.key,
                    expected: bytes.as_deref(),
                    replacement: &replacement,
                };
                let committed = match credit {
                    inventory::Credit::Native(credit) => api
                        .containers
                        .at(world, credit.position, credit.face)
                        .is_some_and(|target| {
                            api.linked.archive.insert(
                                &target,
                                credit.slot,
                                credit.expected,
                                part,
                                edit,
                            )
                        }),
                    inventory::Credit::Content { cell, .. } => {
                        moddedmc_api::multi_entity_cas::require_archive()
                            .is_ok_and(|cas| cas.compare_archive(world, &[cell], edit))
                    }
                };
                if !committed {
                    return false;
                }
                cells = next;
                bytes = Some(replacement);
                true
            },
        );
    }
    if moved != 0 {
        comparator::mark_root(&net.root);
    }
    moved != 0
}

/// Inventory.add: merge into the selected slot, the offhand, then the main inventory,
/// then fill the first free main slot. All or nothing, like craftShift's simulated insert.
fn add_to_inventory(
    api: Runtime,
    slots: &mut [Option<Stack>],
    selected: usize,
    item: &Stack,
) -> bool {
    let max = max_stack(api, item);
    let mut next = slots.to_vec();
    let mut left = item.count;
    for slot in [selected, OFFHAND].into_iter().chain(0..MAIN) {
        if left == 0 {
            break;
        }
        let Some(Some(existing)) = next.get(slot) else {
            continue;
        };
        if !existing.same_item(item) || existing.count >= max {
            continue;
        }
        let add = left.min(max - existing.count);
        let Some(merged) = existing
            .with_count(existing.count + add)
            .and_then(|raw| Stack::parse(&raw))
        else {
            return false;
        };
        next[slot] = Some(merged);
        left -= add;
    }
    for slot in next.iter_mut().take(MAIN) {
        if left == 0 {
            break;
        }
        if slot.is_some() {
            continue;
        }
        let add = left.min(max);
        let Some(placed) = item.with_count(add).and_then(|raw| Stack::parse(&raw)) else {
            return false;
        };
        *slot = Some(placed);
        left -= add;
    }
    if left == 0 {
        slots.clone_from_slice(&next);
    }
    left == 0
}

/// Each successful recipe already belongs to the player before its refills start.
/// A crash can leave an empty cell, but cannot separate a chest debit from its grid credit.
struct CraftState {
    archive: Archive,
    owner: String,
    bytes: Option<Vec<u8>>,
    matrix: [Option<Stack>; 9],
}

impl CraftState {
    fn encode(&mut self) -> Option<Vec<u8>> {
        self.archive
            .grids
            .insert(self.owner.clone(), to_cells(&self.matrix));
        self.archive.encode()
    }

    /// Commit the network debit with the matching grid credit. Refills and viewer
    /// transfers must both respect remote links and the Cradle's disk journal.
    fn take_network(
        &mut self,
        api: Runtime,
        grid_api: Api,
        world: World<'_>,
        index: usize,
        entry: &mut inventory::Entry<'_>,
    ) -> bool {
        if self.matrix[index].is_some() || entry.available == 0 {
            return false;
        }
        let Some(one) = entry.item.with_count(1).and_then(|raw| Stack::parse(&raw)) else {
            return false;
        };
        self.matrix[index] = Some(one);
        let Some(replacement) = self.encode() else {
            self.matrix[index] = None;
            return false;
        };
        let edit = block_output::ArchiveEdit {
            key: grid_api.key,
            expected: self.bytes.as_deref(),
            replacement: &replacement,
        };
        let dimension = world.dimension_id();
        let committed = crate::topology::with_storage(world, entry.dimension, |world| {
            if entry.endpoint.is_cradle() {
                crate::cradle::plan(world, entry.endpoint.target, &entry.item, 1, false)
                    .is_some_and(|cell| cell.with_archive(world, edit))
            } else if let Some(before) = world.entity_snapshot(entry.endpoint.target) {
                world.dimension_id() == dimension
                    && inventory::take_registered_to_archive(&live(api, world), entry, before, edit)
            } else {
                api.containers
                    .at(world, entry.endpoint.target, entry.endpoint.face)
                    .is_some_and(|container| {
                        api.linked
                            .archive
                            .extract(&container, entry.slot, &entry.item.raw, 1, edit)
                    })
            }
        })
        .unwrap_or(false);
        if !committed {
            self.matrix[index] = None;
            return false;
        }
        self.bytes = Some(replacement);
        entry.available -= 1;
        if !entry.endpoint.is_cradle() {
            entry.item.count -= 1;
            if let Some(raw) = entry.item.with_count(entry.item.count) {
                entry.item.raw = raw;
            } else {
                entry.available = 0;
            }
        }
        true
    }

    /// SlotCraftingNetwork.onTake requests one item by id for each newly empty cell.
    fn refill(
        &mut self,
        api: Runtime,
        grid_api: Api,
        world: World<'_>,
        before: &[Option<Stack>; 9],
        entries: &mut [inventory::Entry<'_>],
    ) -> bool {
        let mut changed = false;
        for (index, previous) in before.iter().enumerate() {
            let Some(previous) = previous else { continue };
            if self.matrix[index].is_some() {
                continue;
            }
            for entry in entries
                .iter_mut()
                .filter(|e| e.available != 0 && e.item.id == previous.id)
            {
                if self.take_network(api, grid_api, world, index, entry) {
                    changed = true;
                    break;
                }
            }
        }
        changed
    }
}

/// SlotCraftingNetwork.onTake for a click or ContainerNetwork.craftShift for a shift-click.
fn craft(
    api: Runtime,
    grid_api: Api,
    world: World<'_>,
    source: World<'_>,
    player: &Player<'_>,
    grid: &Grid,
    shift: bool,
) -> bool {
    let Some(net) = grid.network(api, source) else {
        return false;
    };
    let Some((bytes, archive)) = read(grid_api, world) else {
        return false;
    };
    let cells = archive.cells(grid.uuid);
    if !cells
        .iter()
        .zip(&grid.shown)
        .all(|(saved, shown)| same_stack(saved.as_deref(), shown.as_deref()))
    {
        return false;
    }
    let Some(matrix) = parse_cells(&cells) else {
        return false;
    };
    let Some(first) = &grid.preview else {
        return false;
    };
    let full = full_stack(world, grid, &archive);
    let Some((mut snapshot, mut slots)) = player_inventory(grid_api, player) else {
        return false;
    };
    let selected = usize::from(snapshot.selected);
    let max = max_stack(api, first);
    let limit = if shift && full { max } else { first.count };
    let mut state = CraftState {
        matrix,
        archive,
        bytes,
        owner: uuid_key(grid.uuid),
    };
    let mut entries = inventory::linked_list(&live(api, source), &net).unwrap_or_default();
    let mut crafted = 0;
    let mut refilled = false;
    while crafted + first.count <= limit {
        let Some((product, remainders)) =
            recipe(api, world, &state.matrix, grid.selected_recipe.as_deref())
        else {
            break;
        };
        if !product.same_item(first) || product.count != first.count {
            break;
        }
        let mut next_slots = slots.clone();
        let cursor = if shift {
            if !add_to_inventory(api, &mut next_slots, selected, &product) {
                break;
            }
            None
        } else if snapshot.cursor.is_empty() {
            Some(product.raw.clone())
        } else {
            let Some(held) = Stack::parse(&snapshot.cursor) else {
                break;
            };
            if !held.same_item(&product) || held.count + product.count > max {
                break;
            }
            let Some(merged) = held.with_count(held.count + product.count) else {
                break;
            };
            Some(merged)
        };
        let before = state.matrix.clone();
        if !consume(
            api,
            &mut state.matrix,
            remainders,
            &mut next_slots,
            selected,
        ) {
            break;
        }
        let Some(replacement) = state.encode() else {
            break;
        };
        let after = images(&next_slots);
        let edits = slot_edits(&after, &snapshot.slots);
        let cursor_edit = cursor.as_deref().map(|replacement| StackEdit {
            expected: &snapshot.cursor,
            replacement,
        });
        if !commit_archive(
            grid_api,
            player,
            state.bytes.as_deref(),
            &replacement,
            &edits,
            cursor_edit,
        ) {
            break;
        }
        state.bytes = Some(replacement);
        snapshot.slots = after;
        slots = next_slots;
        crafted += product.count;
        refilled |= state.refill(api, grid_api, source, &before, &mut entries);
    }
    if refilled {
        comparator::mark_root(&net.root);
    }
    crafted != 0
}

fn consume(
    api: Runtime,
    matrix: &mut [Option<Stack>; 9],
    remainders: [Option<Stack>; 9],
    slots: &mut [Option<Stack>],
    selected: usize,
) -> bool {
    for (cell, remainder) in matrix.iter_mut().zip(remainders) {
        if let Some(item) = cell.take()
            && item.count > 1
        {
            let Some(rest) = item
                .with_count(item.count - 1)
                .and_then(|raw| Stack::parse(&raw))
            else {
                return false;
            };
            *cell = Some(rest);
        }
        if let Some(remainder) = remainder {
            if cell.is_none() {
                *cell = Some(remainder);
            } else if !add_to_inventory(api, slots, selected, &remainder) {
                return false;
            }
        }
    }
    true
}
