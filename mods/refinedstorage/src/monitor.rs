//! The v3.2.1 Autocrafting Monitor (`AutocraftingMonitorScreen`): the network's
//! tasks with their progress, the current task's items, Cancel and Cancel all.

use super::{
    MENU_SLOTS, OPERATIONS, Role, Runtime, SESSION_TTL, SESSIONS, Session, Stack, autocrafters,
    autocrafting, bridge, current_block, decorated, graph, indicator, network, task,
};
use moddedmc_api::{
    Player, Pos,
    content::World,
    inventory_menu::{Access, Action, Control, MenuKind},
    multi_entity_cas::Participant,
    player_transactions::{
        BlockEntityEdit, LinkedManagedSlotEdit, SlotEdit, require_linked_managed_slot_edit,
        require_linked_managed_slot_edit_v2,
    },
};
use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex},
};

pub const TASK: u64 = 1400;
pub const CANCEL: u64 = 1450;
pub const CANCEL_ALL: u64 = 1451;
pub const PREVIOUS: u64 = 1452;
pub const NEXT: u64 = 1453;
pub const ITEMS_PREVIOUS: u64 = 1454;
pub const ITEMS_NEXT: u64 = 1455;
pub const TASKS_PER_PAGE: usize = 9;
pub(super) const SECURED_PERMISSIONS: [super::security_manager::Permission; 2] = [
    super::security_manager::Permission::Open,
    super::security_manager::Permission::Autocrafting,
];
const ITEM_SLOTS: std::ops::Range<usize> = 9..45;
const PREVIOUS_SLOT: usize = 45;
const ITEMS_PREVIOUS_SLOT: usize = 46;
const CANCEL_SLOT: usize = 48;
const CANCEL_ALL_SLOT: usize = 50;
const ITEMS_NEXT_SLOT: usize = 52;
const NEXT_SLOT: usize = 53;

/// The current task per player; the source keeps it in the open menu.
#[derive(Clone, Copy, Default)]
struct Selection {
    task: u64,
    item_page: usize,
}

static CURRENT: LazyLock<Mutex<HashMap<String, Selection>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// A task the menu listed: the Autocrafter running it and its id.
pub type Listed = (Pos, u64);

type TaskRows = Vec<(Pos, task::Task<autocrafting::Resource>)>;
type Route = (Pos, Option<bridge::WiredGrid>);

fn adjacent(a: Pos, b: Pos) -> bool {
    (0..6).any(|side| network::neighbor(a, side) == Some(b))
}

/// The first charged Receiver monitor is a direct ordinary antenna on one
/// live root, with one owned Autocrafter directly beside that Controller.
pub(super) fn with_receiver<R>(
    api: Runtime,
    local: World<'_>,
    antenna: Pos,
    link: bridge::WiredGrid,
    visit: impl FnOnce(World<'_>, &network::Network, Pos) -> Option<R>,
) -> Option<R> {
    if (link.secured() && !link.secured_monitor()) || !adjacent(antenna, link.receiver_guard()) {
        return None;
    }
    bridge::with_receiver_device(
        api,
        local,
        antenna,
        Role::Wireless,
        Some(link),
        |source, net, _| {
            let [sender, controller] = link.source_guards();
            let providers = autocrafters(net);
            let [provider] = providers.as_slice() else {
                return None;
            };
            if link.secured_monitor() {
                let (bound, incarnation) = link.monitor_provider()?;
                if bound != *provider
                    || source.entity_snapshot(*provider)?.incarnation != incarnation
                {
                    return None;
                }
            }
            // Inspect the unbudgeted root too: a shut-off Manager is not permission
            // to borrow an unguarded charged route, and no second paid card joins it.
            let raw = super::raw_graph(api, source, controller).ok()?;
            if !adjacent(sender, controller)
                || !adjacent(*provider, controller)
                || raw.nodes.iter().any(|(at, node)| {
                    node.role == Role::SecurityManager
                        || (node.role == Role::NetworkTransmitter && *at != sender)
                })
            {
                return None;
            }
            visit(source, net, *provider)
        },
    )
}

fn load_tasks(world: World<'_>, providers: impl IntoIterator<Item = Pos>) -> TaskRows {
    providers
        .into_iter()
        .filter_map(|provider| Some((provider, autocrafting::load(world, provider)?)))
        .flat_map(|(provider, state)| state.tasks.into_iter().map(move |task| (provider, task)))
        .collect()
}

/// Released Monitor and Wireless Monitor both list the connected network's
/// running task statuses; a Receiver view reads the actual remote owner.
fn tasks(api: Runtime, world: World<'_>, (site, link): Route) -> TaskRows {
    if let Some(link) = link {
        return with_receiver(api, world, site, link, |source, _, provider| {
            Some(load_tasks(source, [provider]))
        })
        .unwrap_or_default();
    }
    graph(api, world, site)
        .map(|net| load_tasks(world, autocrafters(&net)))
        .unwrap_or_default()
}

/// The network's tasks now, for Cancel all.
pub fn listed(api: Runtime, world: World<'_>, route: Route) -> Vec<Listed> {
    tasks(api, world, route)
        .iter()
        .map(|(provider, task)| (*provider, task.id))
        .collect()
}

/// The selected task, or the first one as the source falls back to.
pub fn current(player: &str, listed: &[Listed]) -> Option<Listed> {
    let chosen = CURRENT
        .lock()
        .ok()
        .and_then(|current| current.get(player).copied());
    listed
        .iter()
        .find(|(_, id)| Some(*id) == chosen.map(|selection| selection.task))
        .or(listed.first())
        .copied()
}

pub fn select(player: &str, id: u64) {
    if let Ok(mut current) = CURRENT.lock() {
        current.insert(
            player.to_owned(),
            Selection {
                task: id,
                item_page: 0,
            },
        );
    }
}

fn clamp_item_page(page: usize, count: usize) -> usize {
    page.min(count.max(1).div_ceil(ITEM_SLOTS.len()) - 1)
}

fn item_page(player: &str, task: u64, count: usize) -> usize {
    let Ok(mut current) = CURRENT.lock() else {
        return 0;
    };
    let selection = current.entry(player.to_owned()).or_default();
    if selection.task != task {
        *selection = Selection { task, item_page: 0 };
    }
    selection.item_page = clamp_item_page(selection.item_page, count);
    selection.item_page
}

pub fn move_items(player: &str, listed: &[Listed], next: bool) {
    let Some((_, id)) = current(player, listed) else {
        return;
    };
    if let Ok(mut current) = CURRENT.lock() {
        let selection = current.entry(player.to_owned()).or_default();
        if selection.task != id {
            *selection = Selection {
                task: id,
                item_page: 0,
            };
        }
        selection.item_page = if next {
            selection.item_page.saturating_add(1)
        } else {
            selection.item_page.saturating_sub(1)
        };
    }
}

fn state_name(state: task::TaskState) -> &'static str {
    match state {
        task::TaskState::Ready => "Ready",
        task::TaskState::ExtractingInitialResources => "Extracting initial resources",
        task::TaskState::Running => "Running",
        task::TaskState::ReturningInternalStorage => "Returning internal storage",
        task::TaskState::Completed => "Completed",
    }
}

/// `AutocraftingTaskButton.getRunningTimeText`.
fn running_time(started: u64) -> String {
    let total = autocrafting::now_millis().saturating_sub(started) / 1000;
    let (hours, minutes, seconds) = (total / 3600, total % 3600 / 60, total % 60);
    if hours > 0 {
        format!("{hours:02}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

fn shown(item: &Stack, count: u64, lore: &[String], glint: bool) -> Option<Vec<u8>> {
    let mut item = item.clone();
    item.count = u32::try_from(count.clamp(1, 64)).ok()?;
    decorated(&item, None, lore, glint)
}

fn button(id: &str, name: &str) -> Option<Vec<u8>> {
    Stack::of(id).and_then(|icon| decorated(&icon, Some(name), &[], false))
}

/// Fills the menu with the tasks on `page` and the current task's items.
/// Returns the title and every task listed, in order.
pub fn build(
    api: Runtime,
    world: World<'_>,
    route: Route,
    active_player: Option<&str>,
    page: &mut usize,
    slots: &mut [Option<Vec<u8>>],
    controls: &mut Vec<Control>,
) -> (String, Vec<Listed>, Option<Listed>) {
    let tasks = if active_player.is_some() {
        tasks(api, world, route)
    } else {
        Vec::new()
    };
    let listed: Vec<Listed> = tasks
        .iter()
        .map(|(provider, task)| (*provider, task.id))
        .collect();
    let selected = active_player.and_then(|player| current(player, &listed));
    if let Some(player) = active_player {
        render(&tasks, &listed, selected, player, page, slots);
    }
    controls.extend((0..TASKS_PER_PAGE).map(|slot| Control {
        slot: slot as u8,
        tag: TASK + slot as u64,
    }));
    controls.extend(
        [
            (PREVIOUS_SLOT, PREVIOUS),
            (ITEMS_PREVIOUS_SLOT, ITEMS_PREVIOUS),
            (CANCEL_SLOT, CANCEL),
            (CANCEL_ALL_SLOT, CANCEL_ALL),
            (ITEMS_NEXT_SLOT, ITEMS_NEXT),
            (NEXT_SLOT, NEXT),
        ]
        .map(|(slot, tag)| Control {
            slot: slot as u8,
            tag,
        }),
    );
    ("Autocrafting Monitor".to_owned(), listed, selected)
}

pub fn action_slot(tag: u64) -> Option<usize> {
    match tag {
        PREVIOUS => Some(PREVIOUS_SLOT),
        ITEMS_PREVIOUS => Some(ITEMS_PREVIOUS_SLOT),
        CANCEL => Some(CANCEL_SLOT),
        CANCEL_ALL => Some(CANCEL_ALL_SLOT),
        ITEMS_NEXT => Some(ITEMS_NEXT_SLOT),
        NEXT => Some(NEXT_SLOT),
        _ => tag
            .checked_sub(TASK)
            .and_then(|slot| usize::try_from(slot).ok())
            .filter(|slot| *slot < TASKS_PER_PAGE),
    }
}

pub fn access() -> [Access; MENU_SLOTS] {
    [Access {
        take: false,
        insert: false,
    }; MENU_SLOTS]
}

/// While a view is open, never shift a task into an already published slot.
/// Removed tasks leave empty slots until the player explicitly navigates.
fn extend_list(listed: &mut Vec<Listed>, current: impl IntoIterator<Item = Listed>) {
    for task in current {
        if !listed.contains(&task) {
            listed.push(task);
        }
    }
}

fn render(
    tasks: &[(Pos, task::Task<autocrafting::Resource>)],
    listed: &[Listed],
    current: Option<Listed>,
    player: &str,
    page: &mut usize,
    slots: &mut [Option<Vec<u8>>],
) {
    let pages = listed.len().max(1).div_ceil(TASKS_PER_PAGE);
    *page = (*page).min(pages - 1);
    for (slot, identity) in listed
        .iter()
        .skip(*page * TASKS_PER_PAGE)
        .take(TASKS_PER_PAGE)
        .enumerate()
    {
        let Some((provider, task)) = tasks
            .iter()
            .find(|(provider, task)| (*provider, task.id) == *identity)
        else {
            continue;
        };
        let status = task.status();
        let percent = (status.percentage_completed * 100.0).round();
        let lore = [
            format!("{percent}%"),
            state_name(status.state).to_owned(),
            format!("Running for {}", running_time(task.started)),
        ];
        slots[slot] = task.resource.icon(task.amount).and_then(|icon| {
            shown(
                &icon,
                task.amount,
                &lore,
                current == Some((*provider, task.id)),
            )
        });
    }
    if let Some(task) = current
        .and_then(|current| {
            tasks
                .iter()
                .find(|(provider, task)| (*provider, task.id) == current)
        })
        .map(|(_, task)| task)
    {
        let status = task.status();
        let item_page = item_page(player, task.id, status.items.len());
        let item_pages = status.items.len().max(1).div_ceil(ITEM_SLOTS.len());
        for (slot, item) in ITEM_SLOTS.zip(status.items.iter().skip(item_page * ITEM_SLOTS.len())) {
            let mut lines: Vec<String> = [
                ("Extracting", item.extracting),
                ("Stored", item.stored),
                ("Processing", item.processing),
                ("Scheduled", item.scheduled),
                ("Crafting", item.crafting),
            ]
            .into_iter()
            .filter(|(_, amount)| *amount > 0)
            .map(|(label, amount)| format!("{label}: {amount}"))
            .collect();
            let error = match item.kind {
                task::ItemType::Normal => None,
                task::ItemType::Rejected => Some("Machine doesn't accept resource"),
                task::ItemType::NoneFound => Some("No machine found"),
                task::ItemType::Locked => Some("Autocrafter is locked"),
            };
            lines.extend(error.map(str::to_owned));
            if let Some(details) = &item.details {
                lines.push(details.name.clone());
            }
            let count = [
                item.extracting,
                item.stored,
                item.processing,
                item.scheduled,
                item.crafting,
            ]
            .into_iter()
            .max()
            .unwrap_or(1);
            slots[slot] = item
                .resource
                .icon(count)
                .and_then(|icon| shown(&icon, count, &lines, error.is_some()));
        }
        slots[CANCEL_SLOT] = button("minecraft:barrier", "Cancel");
        if item_page > 0 {
            slots[ITEMS_PREVIOUS_SLOT] = button("minecraft:arrow", "Previous items");
        }
        if item_page + 1 < item_pages {
            slots[ITEMS_NEXT_SLOT] = button("minecraft:arrow", "Next items");
        }
    }
    if !tasks.is_empty() {
        slots[CANCEL_ALL_SLOT] = button("minecraft:tnt", "Cancel all");
    }
    if *page > 0 {
        slots[PREVIOUS_SLOT] = indicator("minecraft:arrow");
    }
    if *page + 1 < pages {
        slots[NEXT_SLOT] = indicator("minecraft:arrow");
    }
}

/// Refresh every half-second, including while no Autocrafter is ticking.
pub fn tick(api: Runtime, world: World<'_>, dimension: &str, now: u64) {
    if !now.is_multiple_of(10)
        || !crate::HAS_MONITOR_SESSIONS.load(std::sync::atomic::Ordering::Acquire)
    {
        return;
    }
    let Ok(_guard) = OPERATIONS.try_lock() else {
        return;
    };
    let views = {
        let Ok(sessions) = SESSIONS.lock() else {
            return;
        };
        sessions
            .iter()
            .filter(|(_, session)| {
                session.role == Role::Monitor
                    && session.dimension == dimension
                    && now.saturating_sub(session.created) <= SESSION_TTL
            })
            .map(|(id, session)| (*id, session.clone()))
            .collect::<Vec<_>>()
    };
    for (id, session) in views {
        let secured = session.wired_grid.filter(|link| link.secured_monitor());
        let authorized = if let Some(link) = secured {
            session.owner_uuid.as_deref().is_some_and(|uuid| {
                link.security_witness_uuid(api, world, uuid, &SECURED_PERMISSIONS)
                    .is_some()
            })
        } else {
            super::security_manager::allowed_uuid(
                api,
                world,
                session.site,
                session.owner_uuid.as_deref(),
                super::security_manager::Permission::Open,
            ) && super::security_manager::allowed_uuid(
                api,
                world,
                session.site,
                session.owner_uuid.as_deref(),
                super::security_manager::Permission::Autocrafting,
            )
        };
        if !authorized && secured.is_none() {
            continue;
        }
        let Some(snapshot) = world.entity_snapshot(session.site) else {
            continue;
        };
        if snapshot.incarnation != session.incarnation
            || !crate::blocks::same_view_state(api.content, session.state, snapshot.state)
            || !current_block(api, world, session.site, session.block)
        {
            continue;
        }
        // Exhausted wireless monitors remain open, but must not expose tasks or controls.
        // Check the same exact physical opening stack that authorizes actions.
        let active = authorized
            && session.opened.remote().is_none_or(|(remote, item)| {
                api.entities.players(world).into_iter().any(|id| {
                    api.entities
                        .with_entity(world, id, |entity| {
                            entity.as_player().is_some_and(|player| {
                                player.name() == session.owner
                                    && (secured.is_none()
                                        || super::security_manager::player_uuid(&player)
                                            == session.owner_uuid)
                                    && session.monitor_route_matches(api, world, &player)
                            }) && crate::wireless_energy::charge(
                                entity,
                                remote,
                                item,
                                dimension,
                                session.site,
                                crate::energy::required(),
                                None,
                            )
                            .is_some()
                        })
                        .unwrap_or(false)
                })
            });
        let tasks = if active {
            tasks(api, world, (session.site, session.wired_grid))
        } else {
            Vec::new()
        };
        // A denied or disconnected protected view must retire all previously
        // shown task IDs and controls, not leave stale protected data visible.
        let blank_protected = secured.is_some() && !active;
        let mut listed = if blank_protected {
            Vec::new()
        } else {
            session.tasks.clone()
        };
        extend_list(
            &mut listed,
            tasks.iter().map(|(provider, task)| (*provider, task.id)),
        );
        let mut page = if blank_protected { 0 } else { session.page };
        let mut slots = vec![None; MENU_SLOTS];
        if active {
            render(
                &tasks,
                &listed,
                session.monitor_selected,
                &session.owner,
                &mut page,
                &mut slots,
            );
        }
        if api
            .managed
            .mutate(world, api.matrix_kind, id, &access(), &slots, || {
                world.entity_snapshot(session.site).is_some_and(|current| {
                    current.incarnation == snapshot.incarnation && current.state == snapshot.state
                })
            })
            && let Ok(mut sessions) = SESSIONS.lock()
            && let Some(saved) = sessions.get_mut(&id)
        {
            if blank_protected {
                saved.monitor_selected = None;
                if let Ok(mut current) = CURRENT.lock() {
                    current.remove(&session.owner);
                }
            }
            saved.tasks = listed;
            saved.page = page;
            saved.shown = slots;
        }
    }
}

/// Update only live tasks from the same exact Autocrafter image. Their owned
/// ingredient return remains on the ordinary task tick, not a separate credit
/// minted by the Monitor. Repeated presses against a canceled task are no-ops.
fn cancel_plan(
    world: World<'_>,
    provider: Pos,
    selected: impl Fn(u64) -> bool,
) -> Option<(moddedmc_api::content::EntitySnapshot, Vec<u8>)> {
    let (before, after, ()) = autocrafting::prepare_update(world, provider, |state| {
        let mut changed = false;
        for task in &mut state.tasks {
            if !task.cancelled && selected(task.id) {
                task.cancel();
                changed = true;
            }
        }
        changed.then_some(())
    })?;
    Some((before, after))
}

pub(super) fn receiver_cancel_supported(link: bridge::WiredGrid) -> bool {
    if link.secured_monitor() {
        require_linked_managed_slot_edit_v2().is_ok()
    } else {
        !link.secured() && require_linked_managed_slot_edit().is_ok()
    }
}

pub(super) fn allow_receiver_cancel(
    player: &Player<'_>,
    kind: MenuKind,
    inventory: u64,
    link: bridge::WiredGrid,
) -> bool {
    let controls = &[CANCEL_SLOT as u8, CANCEL_ALL_SLOT as u8];
    if link.secured_monitor() {
        require_linked_managed_slot_edit_v2()
            .is_ok_and(|table| table.allow(player, kind, inventory, controls))
    } else {
        !link.secured()
            && require_linked_managed_slot_edit()
                .is_ok_and(|table| table.allow(player, kind, inventory, controls))
    }
}

pub(super) fn pay_receiver_cancel(api: Runtime, ctx: &Action<'_>, session: &Session) -> bool {
    let Some(link) = session.wired_grid else {
        return false;
    };
    if !receiver_cancel_supported(link) {
        return false;
    }
    let control = match ctx.tag {
        CANCEL => CANCEL_SLOT as u8,
        CANCEL_ALL => CANCEL_ALL_SLOT as u8,
        _ => return false,
    };
    plan_receiver_cancel(api, ctx, session, |remote, local, far, device| {
        let payment = LinkedManagedSlotEdit {
            kind: api.matrix_kind,
            inventory: ctx.inventory,
            control,
            device,
            local,
            remote: &far,
        };
        if link.secured_monitor() {
            require_linked_managed_slot_edit_v2()
                .is_ok_and(|table| table.compare(&ctx.player, ctx.world, remote, payment))
        } else {
            require_linked_managed_slot_edit()
                .is_ok_and(|table| table.compare(&ctx.player, ctx.world, remote, payment))
        }
    }) == Some(true)
}

/// Build the charged Receiver decision. The same exact Manager image that
/// authorizes the protected route is included as an unchanged local guard.
pub(super) fn plan_receiver_cancel<R>(
    api: Runtime,
    ctx: &Action<'_>,
    session: &Session,
    submit: impl FnOnce(World<'_>, &[Participant<'_>], [Participant<'_>; 3], SlotEdit<'_>) -> R,
) -> Option<R> {
    use crate::wireless_energy::Cost;
    if ctx.quick_move || ctx.hotbar().is_some() {
        return None;
    }
    let link = session.wired_grid?;
    let (cost, selected) = match ctx.tag {
        CANCEL => (Cost::Cancel, Some(session.monitor_selected?)),
        CANCEL_ALL => (Cost::CancelAll, None),
        _ => return None,
    };
    let charge = session
        .opened
        .charge(&ctx.player, &session.dimension, session.site, cost)?;
    if !charge.spent_energy() {
        return None;
    }
    with_receiver(api, ctx.world, session.site, link, |source, _, provider| {
        if selected.is_some_and(|(original, _)| original != provider) {
            return None;
        }
        let manager = if link.secured_monitor() {
            Some(link.security_witness(api, ctx.world, &ctx.player, &SECURED_PERMISSIONS)?)
        } else {
            None
        };
        let local = bridge::route_witnesses(ctx.world, [session.site, link.receiver_guard()])?;
        let remote = bridge::route_witnesses(source, link.source_guards())?;
        if link.secured_monitor()
            && (local[0].1.incarnation != session.incarnation
                || !crate::blocks::same_view_state(api.content, session.state, local[0].1.state)
                || !crate::same_view(session.block, &session.snapshot, &local[0].1.nbt)
                || !link.monitor_guards_match(api, &local[1], &remote))
        {
            return None;
        }
        let (before, after) = cancel_plan(source, provider, |id| {
            selected.is_none_or(|(_, target)| id == target)
        })?;
        if let Some((bound, incarnation)) = link.monitor_provider()
            && (bound != provider || before.incarnation != incarnation)
        {
            return None;
        }
        let [sender, controller] = bridge::route_participants(&remote);
        let mut participants = Vec::from(bridge::route_participants(&local));
        if let Some((position, expected)) = manager.as_ref() {
            participants.push(Participant {
                position: *position,
                expected,
                replacement: &expected.nbt,
            });
        }
        Some(submit(
            source,
            &participants,
            [
                sender,
                controller,
                Participant {
                    position: provider,
                    expected: &before,
                    replacement: &after,
                },
            ],
            SlotEdit {
                slot: charge.slot,
                expected: &charge.before,
                replacement: &charge.after,
            },
        ))
    })
}

/// Compare all requested tasks on their real owners in one bounded same-world
/// decision. A committed controller/monitor and every provider preimage must
/// still match; the normal task scheduler alone returns canceled resources.
fn cancel_cohort(
    api: Runtime,
    player: &Player<'_>,
    world: World<'_>,
    view: (Pos, &moddedmc_api::content::EntitySnapshot),
    targets: &[Listed],
    providers: &[Pos],
    charge: Option<&crate::wireless_energy::Charge>,
) -> Option<bool> {
    use moddedmc_api::multi_entity_cas;
    let (site, view_before) = view;
    let net = graph(api, world, site).ok()?;
    let connected = autocrafters(&net);
    if providers
        .iter()
        .any(|provider| !connected.contains(provider))
    {
        return None;
    }
    let mut changed_any = false;
    let mut edits = Vec::new();
    for &provider in providers {
        let (before, after, changed) = autocrafting::prepare_update(world, provider, |state| {
            // A different or removed task must not turn a stale cohort into
            // a smaller paid decision. Already canceled tasks are valid guards.
            if targets
                .iter()
                .any(|&(at, id)| at == provider && !state.tasks.iter().any(|task| task.id == id))
            {
                return None;
            }
            let mut changed = false;
            for task in &mut state.tasks {
                if !task.cancelled && targets.contains(&(provider, task.id)) {
                    task.cancel();
                    changed = true;
                }
            }
            Some(changed)
        })?;
        if !crate::blocks::node(api.content, before.state)
            .is_some_and(|node| node.role == Role::Autocrafter)
        {
            return None;
        }
        let replacement = if changed { after } else { before.nbt.clone() };
        changed_any |= changed;
        edits.push((provider, before, replacement));
    }
    if !changed_any {
        return Some(false);
    }
    // The local Controller and actual opened position are unchanged guard
    // cells, not additional task owners. Physical topology was checked
    // with the same live graph as the ordinary action.
    for guard in [site, net.controller] {
        if edits.iter().any(|(position, _, _)| *position == guard) {
            continue;
        }
        let before = if guard == site {
            view_before.clone()
        } else {
            let before = world.entity_snapshot(guard)?;
            if !crate::blocks::node(api.content, before.state)
                .is_some_and(|node| node.role == Role::Controller)
            {
                return None;
            }
            before
        };
        let replacement = before.nbt.clone();
        edits.push((guard, before, replacement));
    }
    let participants = edits
        .iter()
        .map(|(position, before, replacement)| Participant {
            position: *position,
            expected: before,
            replacement,
        })
        .collect::<Vec<_>>();
    if let Some(charge) = charge {
        let table = multi_entity_cas::require_player().ok()?;
        player.with_entity_context(|_, entity| {
            table.compare_player(
                world,
                entity,
                &[SlotEdit {
                    slot: charge.slot,
                    expected: &charge.before,
                    replacement: &charge.after,
                }],
                &participants,
                None,
            )
        })
    } else {
        Some(
            multi_entity_cas::require()
                .ok()?
                .compare(world, &participants),
        )
    }
}

/// `cancel(TaskId)`, or every listed task for Cancel all. Returns whether any changed.
pub fn cancel(
    api: Runtime,
    player: &Player<'_>,
    world: World<'_>,
    view: (Pos, &moddedmc_api::content::EntitySnapshot),
    targets: &[Listed],
    charge: Option<&crate::wireless_energy::Charge>,
) -> bool {
    use moddedmc_api::multi_entity_cas;
    let mut seen = HashSet::new();
    let providers: Vec<Pos> = targets
        .iter()
        .map(|(provider, _)| *provider)
        .filter(|provider| seen.insert(*provider))
        .collect();
    // Existing older Hosts and larger networks retain their ordinary
    // cancellation behavior. Never fall back after a negotiated cohort
    // refuses, and keep the original single-provider path.
    let bound = moddedmc_api::abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS - 2;
    if (2..=bound).contains(&providers.len())
        && if charge.is_some() {
            multi_entity_cas::require_player().is_ok()
        } else {
            multi_entity_cas::require().is_ok()
        }
    {
        return cancel_cohort(api, player, world, view, targets, &providers, charge)
            .unwrap_or(false);
    }
    let mut changed = false;
    for provider in providers {
        let Some((snapshot, replacement)) =
            cancel_plan(world, provider, |id| targets.contains(&(provider, id)))
        else {
            continue;
        };
        // Pay exactly once for Cancel All, alongside its first changed provider.
        // Later providers remain independent live entity commits.
        if let Some(charge) = charge.filter(|_| !changed) {
            if !player
                .with_entity_context(|_, entity| {
                    api.player_transactions.compare(
                        world,
                        entity,
                        &[SlotEdit {
                            slot: charge.slot,
                            expected: &charge.before,
                            replacement: &charge.after,
                        }],
                        Some(BlockEntityEdit {
                            position: provider,
                            expected: &snapshot,
                            replacement: &replacement,
                        }),
                    )
                })
                .unwrap_or(false)
            {
                return false;
            }
            changed = true;
        } else {
            changed |= world.compare_entity(provider, &snapshot, &replacement);
        }
    }
    changed
}
