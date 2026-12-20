//! Searchable, read-only Grid pages. The slots are controls, including empty
//! cells, so an edit can refill an empty page without replacing the screen.
use crate::{
    MENU_SLOTS, NEXT, NEXT_SESSION, OPERATIONS, PREVIOUS, RUNTIME, Runtime, SESSION_TTL, Stack,
    decorated, fluid_storage, indicator, matrix_menu, monitor, portable_grid, security_manager,
};
use moddedmc_api::{
    Player,
    content::World,
    inventory_menu::{Action, Control, GhostClick, GhostClickKind, ManagedSlots},
};
use std::{
    collections::HashMap,
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

pub(crate) const CAPACITY: usize = 45;

#[derive(Clone)]
pub(crate) enum Target {
    Fluid(fluid_storage::Grid),
    Portable(portable_grid::Grid),
}

pub(crate) struct Layout {
    pub title: String,
    pub slots: Vec<Option<Vec<u8>>>,
    pub controls: Vec<Control>,
}

impl Layout {
    pub fn button(&mut self, slot: u8, tag: u64, icon: &str, label: &str) {
        self.slots[usize::from(slot)] =
            Stack::of(icon).and_then(|stack| decorated(&stack, Some(label), &[], false));
        self.controls.push(Control { slot, tag });
    }
}

#[derive(Clone)]
pub(crate) struct Page {
    pub query: String,
    pub index: usize,
    pages: usize,
}

impl Page {
    pub fn select<T>(&mut self, entries: Vec<T>, first_tag: u64) -> (Vec<T>, Layout) {
        self.pages = entries.len().max(1).div_ceil(CAPACITY);
        self.index = self.index.min(self.pages - 1);
        let visible = entries
            .into_iter()
            .skip(self.index * CAPACITY)
            .take(CAPACITY)
            .collect();
        let mut controls: Vec<_> = (0..CAPACITY)
            .map(|slot| Control {
                slot: slot as u8,
                tag: first_tag + slot as u64,
            })
            .collect();
        controls.extend([
            Control {
                slot: 45,
                tag: PREVIOUS,
            },
            Control {
                slot: 53,
                tag: NEXT,
            },
        ]);
        let mut slots = vec![None; MENU_SLOTS];
        if self.index > 0 {
            slots[45] = indicator("minecraft:arrow");
        }
        if self.index + 1 < self.pages {
            slots[53] = indicator("minecraft:arrow");
        }
        (
            visible,
            Layout {
                title: String::new(),
                slots,
                controls,
            },
        )
    }

    pub fn title(&self, name: &str) -> String {
        format!("{name} - page {} / {}", self.index + 1, self.pages)
    }
}

#[derive(Clone)]
struct View {
    owner: String,
    dimension: String,
    expires: u64,
    typed_fluids: bool,
    page: Page,
    target: Target,
}

static VIEWS: LazyLock<Mutex<HashMap<u64, Arc<View>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

static HAS_PLACED: AtomicBool = AtomicBool::new(false);

fn placed(view: &View) -> bool {
    matches!(&view.target, Target::Portable(grid) if grid.is_placed())
}

pub(crate) fn typed_fluids(id: u64) -> bool {
    get(id).is_some_and(|view| view.typed_fluids)
}

fn get(id: u64) -> Option<Arc<View>> {
    VIEWS.lock().ok()?.get(&id).cloned()
}

impl View {
    fn preview_rows(&self) -> u64 {
        match &self.target {
            Target::Fluid(grid) if self.typed_fluids => grid.preview_rows,
            _ => 0,
        }
    }

    fn valid(&self, api: Runtime, world: World<'_>, player: &Player<'_>, opening: bool) -> bool {
        world.dimension_id() == Some(&self.dimension)
            && moddedmc_api::tick_count() <= self.expires
            && security_manager::player_uuid(player).as_ref() == Some(&self.owner)
            && match &self.target {
                Target::Fluid(grid) => grid.valid(api, world, player, &self.dimension),
                Target::Portable(grid) => grid.valid(api, world, player, opening),
            }
    }

    fn searchable(&self) -> bool {
        !matches!(&self.target, Target::Portable(grid) if grid.deposit)
    }

    fn draw(&mut self, api: Runtime, world: World<'_>, player: &Player<'_>) -> Option<Layout> {
        match &mut self.target {
            Target::Fluid(grid) => grid.draw(api, world, player, &mut self.page),
            Target::Portable(grid) => grid.draw(api, world, player, &mut self.page),
        }
    }
}

thread_local! {
    // During a held Portable Grid's initial open the host still owns the staged hand.
    // Never authorize a click or an edit against that pre-writeback slot.
    static OPENING: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

pub(crate) fn valid(id: u64, world: World<'_>, player: &Player<'_>) -> bool {
    RUNTIME.get().copied().is_some_and(|api| {
        get(id).is_some_and(|view| view.valid(api, world, player, OPENING.get() == Some(id)))
    })
}

pub(crate) fn open(
    api: Runtime,
    world: World<'_>,
    player: &Player<'_>,
    target: Target,
    index: usize,
    query: &str,
) -> Option<()> {
    let now = moddedmc_api::tick_count();
    // A held device pays the existing player-only transaction. A wired,
    // wireless or placed device needs the separately negotiated world-cell
    // operation. A foreign or unloaded endpoint retains its real result slots.
    let typed_fluids = match &target {
        Target::Fluid(grid) => {
            moddedmc_api::multi_entity_cas::require_catalogue_menu().is_ok()
                && grid.catalogue_cells_owned(api, world)
        }
        Target::Portable(grid) => {
            grid.container_fluid()
                && (!grid.is_placed()
                    || moddedmc_api::multi_entity_cas::require_catalogue_menu().is_ok())
        }
    };
    let mut view = View {
        owner: security_manager::player_uuid(player)?,
        dimension: world.dimension_id()?.into(),
        expires: now.saturating_add(SESSION_TTL),
        typed_fluids,
        page: Page {
            query: query.into(),
            index,
            pages: 1,
        },
        target,
    };
    let layout = view.draw(api, world, player)?;
    let preview = view.preview_rows();
    let searchable = view.searchable();
    let fluids = match &view.target {
        Target::Fluid(_) => true,
        Target::Portable(grid) => grid.container_fluid(),
    };
    let portable_items = matches!(&view.target, Target::Portable(grid) if grid.item_catalogue(api));
    let portable_withdrawal = matches!(&view.target, Target::Portable(grid) if !grid.deposit);
    let stock_cells = (1 << CAPACITY) - 1;
    let legacy_results = (portable_withdrawal || fluids) && !portable_items && !typed_fluids;
    let id = NEXT_SESSION.fetch_add(1, Ordering::Relaxed);
    {
        let mut views = VIEWS.lock().ok()?;
        views.retain(|_, saved| saved.owner != view.owner && saved.expires >= now);
        if placed(&view) {
            HAS_PLACED.store(true, Ordering::Release);
        }
        views.insert(id, Arc::new(view));
    }
    let previous = OPENING.replace(Some(id));
    let opened = api.managed.open(
        player,
        api.matrix_kind,
        id,
        &layout.title,
        ManagedSlots {
            world,
            access: &monitor::access(),
            controls: &layout.controls,
            context: &matrix_menu::context(id),
        },
        || Some(layout.slots),
    );
    let opened = opened
        && (!legacy_results
            || api
                .result_actions
                .allow(player, api.matrix_kind, id, stock_cells))
        && (!(fluids || portable_items)
            || api.catalogue.allow(
                player,
                api.matrix_kind,
                id,
                if portable_items {
                    stock_cells
                } else if typed_fluids {
                    stock_cells | (1 << CAPACITY)
                } else {
                    1 << CAPACITY
                },
                0,
                true,
            ));
    if opened && searchable {
        // Attaching the search field validates the menu a second time, still
        // before the server writes a held Grid's opening debit to its slot.
        super::attach(api, player, id, query);
        if portable_items {
            moddedmc_api::native_screen::enable_catalogue_wheel(player, api.matrix_kind, id);
        } else if typed_fluids {
            moddedmc_api::native_screen::enable_catalogue_insert(
                player,
                api.matrix_kind,
                id,
                stock_cells,
            );
            if preview != 0 {
                moddedmc_api::native_screen::enable_catalogue_preview(
                    player,
                    api.matrix_kind,
                    id,
                    preview,
                );
            }
        }
    }
    OPENING.set(previous);
    if !opened {
        VIEWS.lock().ok()?.remove(&id);
        return None;
    }
    Some(())
}

/// Two hand/use packets for one still-open placed Grid are not two visits.
pub(crate) fn placed_portable_open(
    api: Runtime,
    world: World<'_>,
    player: &Player<'_>,
    site: moddedmc_api::Pos,
) -> bool {
    let Some(owner) = security_manager::player_uuid(player) else {
        return false;
    };
    let candidates: Vec<_> = match VIEWS.lock() {
        Ok(views) => views
            .iter()
            .filter(|(_, view)| {
                view.owner == owner
                    && world.dimension_id() == Some(view.dimension.as_str())
                    && matches!(&view.target, Target::Portable(grid) if grid.placed_at(site))
            })
            .map(|(id, view)| (*id, Arc::clone(view)))
            .collect(),
        Err(_) => return false,
    };
    candidates.into_iter().any(|(id, view)| {
        api.cursor.get(player, api.matrix_kind, id).is_some()
            && view.valid(api, world, player, false)
    })
}

/// Replace only the placed Portable Grid's content projection after a paid
/// cursor action. The managed view, its cursor and its search field stay open.
pub(crate) fn redraw_portable(
    api: Runtime,
    ctx: &Action<'_>,
    grid: portable_grid::Grid,
) -> Option<()> {
    let view = get(ctx.inventory)?;
    if !matches!(view.target, Target::Portable(_)) {
        return None;
    }
    redraw(
        api,
        ctx.world,
        &ctx.player,
        ctx.inventory,
        view,
        Some(Target::Portable(grid)),
    )
}

pub(crate) fn redraw_fluid(
    api: Runtime,
    world: World<'_>,
    player: &Player<'_>,
    inventory: u64,
) -> Option<()> {
    let view = get(inventory)?;
    if !matches!(view.target, Target::Fluid(_)) {
        return None;
    }
    // The last FE can pay the cursor. Redraw the existing view instead of
    // opening another screen and implicitly moving or dropping that cursor.
    redraw(api, world, player, inventory, view, None)
}

fn redraw(
    api: Runtime,
    world: World<'_>,
    player: &Player<'_>,
    inventory: u64,
    view: Arc<View>,
    target: Option<Target>,
) -> Option<()> {
    let mut edited = (*view).clone();
    if let Some(target) = target {
        edited.target = target;
    }
    let layout = edited.draw(api, world, player)?;
    if !api.managed.mutate(
        world,
        api.matrix_kind,
        inventory,
        &monitor::access(),
        &layout.slots,
        || true,
    ) {
        return None;
    }
    let preview = edited.preview_rows();
    {
        let mut views = VIEWS.lock().ok()?;
        let current = views.get_mut(&inventory)?;
        if !Arc::ptr_eq(current, &view) {
            return None;
        }
        *current = Arc::new(edited);
    }
    if preview != view.preview_rows() {
        moddedmc_api::native_screen::enable_catalogue_preview(
            player,
            api.matrix_kind,
            inventory,
            preview,
        );
    }
    Some(())
}

/// One placed Grid can have more than one genuine viewer. Refresh the
/// original authenticated views without re-opening or moving their cursors.
pub(crate) fn tick_placed(api: Runtime, world: World<'_>, now: u64) {
    if !now.is_multiple_of(4) || !HAS_PLACED.load(Ordering::Acquire) {
        return;
    }
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let Ok(_operation) = OPERATIONS.try_lock() else {
        return;
    };
    let candidates = {
        let Ok(mut views) = VIEWS.lock() else {
            return;
        };
        views.retain(|_, view| view.expires >= now);
        HAS_PLACED.store(views.values().any(|view| placed(view)), Ordering::Release);
        views
            .iter()
            .filter(|(_, view)| view.dimension == dimension && placed(view))
            .map(|(id, view)| (*id, Arc::clone(view)))
            .collect::<Vec<_>>()
    };
    let mut players = None;
    for (id, view) in candidates {
        if !api.managed.is_open(world, api.matrix_kind, id) {
            if let Ok(mut views) = VIEWS.lock()
                && views
                    .get(&id)
                    .is_some_and(|actual| Arc::ptr_eq(actual, &view))
            {
                views.remove(&id);
            }
            continue;
        }
        let Target::Portable(grid) = &view.target else {
            continue;
        };
        let Some(projection) = grid.live_projection(api, world) else {
            continue;
        };
        for &entity_id in players
            .get_or_insert_with(|| api.entities.players(world))
            .iter()
        {
            let found = api.entities.with_entity(world, entity_id, |entity| {
                let Some(player) = entity.as_player() else {
                    return false;
                };
                if !view.valid(api, world, &player, false)
                    || api.cursor.get(&player, api.matrix_kind, id).is_none()
                {
                    return false;
                }
                let _ = redraw(
                    api,
                    world,
                    &player,
                    id,
                    Arc::clone(&view),
                    Some(Target::Portable(projection.clone())),
                );
                true
            });
            if found == Some(true) {
                break;
            }
        }
    }
}

/// Called from the same validated ghost/catalogue hook as the wired Item Grid.
pub(super) fn catalogue_click(api: Runtime, ctx: &GhostClick<'_>) -> bool {
    let Some(view) = get(ctx.inventory) else {
        return false;
    };
    if let Target::Portable(grid) = &view.target
        && grid.item_catalogue(api)
    {
        if ctx.context == matrix_menu::context(ctx.inventory)
            && view.valid(api, ctx.world, &ctx.player, false)
        {
            grid.item_click(api, ctx);
        }
        return true;
    }
    let accepts = match &view.target {
        Target::Fluid(grid) => {
            !grid.depleted(&ctx.player, &view.dimension)
                && (!view.typed_fluids || grid.catalogue_cells_owned(api, ctx.world))
        }
        Target::Portable(grid) => grid.container_fluid(),
    };
    if accepts
        && ctx.context == matrix_menu::context(ctx.inventory)
        && view.valid(api, ctx.world, &ctx.player, false)
    {
        if ctx.player_slot.is_some() {
            match &view.target {
                Target::Fluid(grid) => grid.shift_container(api, ctx),
                Target::Portable(grid) => grid.shift_container(api, ctx),
            }
        } else if ctx.button == moddedmc_api::abi::MENU_CATALOGUE_PREVIEW {
            if view.typed_fluids
                && ctx.kind == GhostClickKind::Pickup
                && ctx.cursor.is_none()
                && let (Target::Fluid(grid), Some(slot)) = (&view.target, ctx.slot)
            {
                let action = Action {
                    player: ctx.player,
                    world: ctx.world,
                    inventory: ctx.inventory,
                    tag: 0,
                    quick_move: false,
                };
                grid.preview_row(api, &action, slot);
            }
        } else if view.typed_fluids
            && matches!(ctx.kind, GhostClickKind::Pickup | GhostClickKind::QuickMove)
            && let Some(slot) = ctx.slot.filter(|&s| s < CAPACITY)
            && let Some(gesture) = fluid_storage::FluidClick::from_catalogue(ctx)
        {
            let action = Action {
                player: ctx.player,
                world: ctx.world,
                inventory: ctx.inventory,
                tag: 0,
                quick_move: ctx.kind == GhostClickKind::QuickMove,
            };
            match &view.target {
                Target::Fluid(grid) => {
                    grid.catalogue_action(api, &action, &view.page, &view.dimension, slot, gesture)
                }
                Target::Portable(grid) => {
                    grid.fluid_catalogue_action(api, &action, &view.page, slot, gesture)
                }
            }
        } else if ctx.kind == GhostClickKind::Pickup
            && ctx.slot == Some(CAPACITY)
            && ctx.button == 0
            && ctx.cursor.is_none()
            && view.page.index > 0
        {
            // Previous and player-slot shifts remain genuine catalogue controls,
            // including when result slots handle older block-backed menus.
            let _ = open(
                api,
                ctx.world,
                &ctx.player,
                view.target.clone(),
                view.page.index - 1,
                &view.page.query,
            );
        }
    }
    true
}

/// Called with OPERATIONS held, like a regular Grid search.
pub(super) fn submit(api: Runtime, world: World<'_>, player: &Player<'_>, id: u64, text: &str) {
    let Some(view) = get(id) else { return };
    if !view.searchable() || !view.valid(api, world, player, false) {
        return;
    }
    let mut edited = (*view).clone();
    edited.page.query = text.into();
    edited.page.index = 0;
    let Some(layout) = edited.draw(api, world, player) else {
        return;
    };
    if api.managed.mutate(
        world,
        api.matrix_kind,
        id,
        &monitor::access(),
        &layout.slots,
        || true,
    ) && let Ok(mut views) = VIEWS.lock()
        && let Some(open) = views.get_mut(&id)
    {
        *open = Arc::new(edited);
    }
}

pub(crate) fn action(api: Runtime, ctx: &Action<'_>) -> bool {
    if get(ctx.inventory).is_none() {
        return false;
    }
    let Ok(_guard) = OPERATIONS.lock() else {
        return true;
    };
    let Some(view) = get(ctx.inventory) else {
        return true;
    };
    if !view.valid(api, ctx.world, &ctx.player, false)
        || matches!(&view.target, Target::Fluid(grid) if grid.depleted(&ctx.player, &view.dimension))
    {
        return true;
    }
    let page = &view.page;
    if matches!(ctx.tag, PREVIOUS | NEXT) {
        let index = match ctx.tag {
            PREVIOUS if page.index > 0 => page.index - 1,
            NEXT if page.index + 1 < page.pages => page.index + 1,
            _ => return true,
        };
        let _ = open(
            api,
            ctx.world,
            &ctx.player,
            view.target.clone(),
            index,
            &page.query,
        );
    } else if view.searchable() && crate::grid_preferences::toggle(ctx.world, &ctx.player, ctx.tag)
    {
        let _ = open(
            api,
            ctx.world,
            &ctx.player,
            view.target.clone(),
            0,
            &page.query,
        );
    } else {
        match &view.target {
            Target::Fluid(grid) => grid.action(api, ctx, page, &view.dimension),
            Target::Portable(grid) => grid.action(api, ctx, page),
        }
    }
    true
}
