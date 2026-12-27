//! AbstractGridScreen and the Fabric item insertion and extraction strategies.
use crate::{
    Network, OPERATIONS, Opened, RUNTIME, Role, Runtime, SESSIONS, Session, Stack, ViewMode,
    autocrafting, claim_outputs,
    item_exchange::{Change, Route},
    mixed_export::native_stack,
    notify_inserted, player_storage,
    security_manager::{self, Permission},
    show_view_scoped,
    stack::ViewType,
    storage_policy, transfer,
    wireless_energy::{Charge, Cost},
    with_grid_network,
};
use moddedmc_api::{
    containers::{self, CatalogueEnd, CatalogueView, NativeSlotCredit, NativeSlotDebit},
    inventory_menu::{CATALOGUE_SINGLE, GhostClick, GhostClickKind},
};

mod charged_cohort;
mod ordinary_item_pair;
mod relayed;

/// Ordinary Auto-view gestures here use exactly one finite owned item Storage
/// Block. Other views and provider topologies keep their existing behavior.
fn ordinary_auto_shift_storage(net: &Network) -> Option<moddedmc_api::Pos> {
    let [site] = net.storage_blocks.as_slice() else {
        return None;
    };
    if net
        .nodes
        .get(site)
        .is_none_or(|node| node.role != Role::Storage)
        || !net.drives.is_empty()
        || !net.external.is_empty()
        || !net.transmitters.is_empty()
        || !net.bridges.is_empty()
        || !net.nodes.values().all(|node| {
            matches!(
                node.role,
                Role::Controller
                    | Role::Cable
                    | Role::Storage
                    | Role::Grid
                    | Role::PatternGrid
                    | Role::Autocrafter
            )
        })
    {
        return None;
    }
    Some(*site)
}

#[cfg(test)]
mod ordinary_auto_shift_tests {
    use super::*;
    use crate::network::Node;
    use moddedmc_api::Pos;

    #[test]
    fn ordinary_auto_gestures_keep_preview_and_deposit_separate() {
        use moddedmc_api::abi::{
            MENU_CATALOGUE_INSERT_ENTIRE, MENU_CATALOGUE_INSERT_SINGLE, MENU_CATALOGUE_PREVIEW,
        };
        assert!(ordinary_auto_withdraw(GhostClickKind::Pickup, 0));
        assert!(ordinary_auto_withdraw(GhostClickKind::Pickup, 1));
        assert!(ordinary_auto_withdraw(GhostClickKind::QuickMove, 0));
        assert!(!ordinary_auto_withdraw(GhostClickKind::QuickMove, 1));
        assert!(!ordinary_auto_withdraw(
            GhostClickKind::Pickup,
            MENU_CATALOGUE_PREVIEW
        ));
        assert_eq!(
            auto_modified(GhostClickKind::Pickup, MENU_CATALOGUE_PREVIEW, false),
            Some(AutoModified::Preview)
        );
        assert_eq!(
            auto_modified(GhostClickKind::Pickup, MENU_CATALOGUE_INSERT_ENTIRE, true),
            Some(AutoModified::Insert { single: false })
        );
        assert_eq!(
            auto_modified(GhostClickKind::Pickup, MENU_CATALOGUE_INSERT_SINGLE, true),
            Some(AutoModified::Insert { single: true })
        );
        assert_eq!(
            auto_modified(GhostClickKind::Pickup, MENU_CATALOGUE_PREVIEW, true),
            None
        );
        assert_eq!(
            auto_modified(GhostClickKind::Pickup, MENU_CATALOGUE_INSERT_SINGLE, false),
            None
        );
        assert_eq!(
            auto_modified(GhostClickKind::QuickMove, MENU_CATALOGUE_PREVIEW, false),
            None
        );
    }

    #[test]
    fn ordinary_auto_shift_needs_one_local_owned_bank() {
        let controller = Pos { x: 0, y: 0, z: 0 };
        let storage = Pos { x: 1, y: 0, z: 0 };
        let other = Pos { x: 2, y: 0, z: 0 };
        let node = |role| Node {
            role,
            face: 0,
            relay_open: false,
            channel: None,
        };
        let net = Network {
            controller,
            nodes: [
                (controller, node(Role::Controller)),
                (storage, node(Role::Storage)),
                (other, node(Role::Grid)),
            ]
            .into_iter()
            .collect(),
            drives: Vec::new(),
            storage_blocks: vec![storage],
            external: Vec::new(),
            transmitters: Vec::new(),
            bridges: Vec::new(),
        };
        assert_eq!(ordinary_auto_shift_storage(&net), Some(storage));
        let mut none = net.clone();
        none.storage_blocks.clear();
        assert_eq!(ordinary_auto_shift_storage(&none), None);
        let mut two = net.clone();
        two.storage_blocks.push(other);
        assert_eq!(ordinary_auto_shift_storage(&two), None);
        let mut changed = net.clone();
        changed.nodes.insert(storage, node(Role::Grid));
        assert_eq!(ordinary_auto_shift_storage(&changed), None);
        for role in [
            Role::Drive,
            Role::Interface,
            Role::External,
            Role::NetworkReceiver,
            Role::NetworkTransmitter,
            Role::Relay,
            Role::Wireless,
        ] {
            let mut excluded = net.clone();
            excluded.nodes.insert(other, node(role));
            assert_eq!(ordinary_auto_shift_storage(&excluded), None);
        }
    }
}

fn ordinary_auto_network(
    api: Runtime,
    world: moddedmc_api::content::World<'_>,
    session: &Session,
) -> Option<Network> {
    let grid = session.grid.as_ref()?;
    if session.role != Role::Grid
        || session.block != Role::Grid
        || session.opened != Opened::AtBlock
        || session.wired_grid.is_some()
        || !matches!(grid.scope, super::StockScope::Source)
        || grid.serial
        || grid.preferences.view != ViewType::Autocraftable
    {
        return None;
    }
    let net = crate::graph(api, world, session.site).ok()?;
    let site = ordinary_auto_shift_storage(&net)?;
    let tier = crate::storage_block_tier(api, world, site)?;
    (!tier.fluid() && !tier.unlimited()).then_some(net)
}

// This view only advertises craftable rows. Empty sample cells send no
// modifier gesture; keeping the mask fixed also covers the next search page.
pub(crate) fn ordinary_auto_preview_rows(
    api: Runtime,
    world: moddedmc_api::content::World<'_>,
    session: &Session,
) -> Option<u64> {
    ordinary_auto_network(api, world, session)?;
    Some(session.grid.as_ref()?.samples())
}

fn ordinary_auto_withdraw(kind: GhostClickKind, button: i32) -> bool {
    matches!(
        (kind, button),
        (GhostClickKind::QuickMove, 0) | (GhostClickKind::Pickup, 0 | 1)
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AutoModified {
    Preview,
    Insert { single: bool },
}

fn auto_modified(kind: GhostClickKind, button: i32, cursor: bool) -> Option<AutoModified> {
    use moddedmc_api::abi::{
        MENU_CATALOGUE_INSERT_ENTIRE, MENU_CATALOGUE_INSERT_SINGLE, MENU_CATALOGUE_PREVIEW,
    };
    if kind != GhostClickKind::Pickup {
        return None;
    }
    match (button, cursor) {
        (MENU_CATALOGUE_PREVIEW, false) => Some(AutoModified::Preview),
        (MENU_CATALOGUE_INSERT_ENTIRE, true) => Some(AutoModified::Insert { single: false }),
        (MENU_CATALOGUE_INSERT_SINGLE, true) => Some(AutoModified::Insert { single: true }),
        _ => None,
    }
}

fn click_inner(api: Runtime, ctx: &GhostClick<'_>, session: &Session) {
    let Some(grid) = &session.grid else { return };
    let Some(slot) = ctx.slot else { return };
    let Some(before) = super::current(api, ctx.world, &ctx.player, session) else {
        return;
    };
    if session.matrix.as_ref().is_some_and(|shown| {
        !crate::matrix::decode(&before.nbt).is_some_and(|(saved, _)| saved.same(shown))
    }) {
        crate::matrix_menu::queue(&session.dimension, session.site);
        return;
    }

    let mut auto_network = None;
    let modified = if matches!(
        ctx.button,
        moddedmc_api::abi::MENU_CATALOGUE_PREVIEW
            | moddedmc_api::abi::MENU_CATALOGUE_INSERT_ENTIRE
            | moddedmc_api::abi::MENU_CATALOGUE_INSERT_SINGLE
    ) {
        if ctx.player_slot.is_some() || slot >= 64 || grid.samples() & (1u64 << slot) == 0 {
            return;
        }
        let Some(mode) = auto_modified(ctx.kind, ctx.button, ctx.cursor.is_some()) else {
            return;
        };
        let Some(net) = ordinary_auto_network(api, ctx.world, session) else {
            return;
        };
        if mode == AutoModified::Preview {
            let Some(record) = grid.get(slot - grid.start) else {
                return;
            };
            // The host routes this authenticated preview without a payment
            // scope. Recheck the current recipe before opening the quote.
            if !crate::craftable(api, ctx.world, &net)
                .iter()
                .any(|output| output.same_item(&record.sample))
            {
                return;
            }
            show_view_scoped(
                &ctx.player,
                ctx.world,
                session.site,
                session.page,
                session.opened,
                ViewMode::Request(autocrafting::Resource::Item(record.sample.clone()), 1),
                session.wired_grid,
            );
            return;
        }
        auto_network = Some(net);
        Some(mode)
    } else {
        None
    };
    let gesture = if let Some(physical) = ctx.player_slot {
        if ctx.kind != GhostClickKind::QuickMove || physical >= 36 {
            return;
        }
        let Some(item) = ctx.stack.and_then(Stack::parse) else {
            return;
        };
        Gesture::deposit(item, Some(physical as u8), false)
    } else if slot >= 64 || grid.samples() & (1u64 << slot) == 0 {
        return;
    } else if let Some(held) = ctx.cursor {
        let Some(item) = Stack::parse(held) else {
            return;
        };
        if ctx.button == CATALOGUE_SINGLE {
            return;
        }
        Gesture::deposit(
            item,
            None,
            ctx.button == 1 || modified == Some(AutoModified::Insert { single: true }),
        )
    } else {
        let Some(record) = grid.get(slot - grid.start) else {
            return;
        };
        if record.total > 0
            && grid.preferences.view == ViewType::Autocraftable
            && ordinary_auto_withdraw(ctx.kind, ctx.button)
        {
            auto_network = ordinary_auto_network(api, ctx.world, session);
        }
        if record.total == 0
            || (grid.preferences.view == ViewType::Autocraftable && auto_network.is_none())
        {
            show_view_scoped(
                &ctx.player,
                ctx.world,
                session.site,
                session.page,
                session.opened,
                ViewMode::Request(autocrafting::Resource::Item(record.sample.clone()), 1),
                session.wired_grid,
            );
            return;
        }
        let Some(shown) = ctx.stack.and_then(Stack::parse) else {
            return;
        };
        if !shown.same_item(&record.sample) || shown.count != record.total.min(64) as u32 {
            return;
        }
        let Some(limit) = shown
            .with_count(1)
            .and_then(|raw| api.stacks.info(&raw))
            .map(|info| info.max_count)
        else {
            return;
        };
        let available = record.total.min(u64::from(limit)) as u32;
        let mut amount = match ctx.button {
            1 => (available / 2).max(1),
            CATALOGUE_SINGLE => 1,
            _ => available,
        };
        let quick = ctx.kind == GhostClickKind::QuickMove;
        if quick {
            amount = capacity(ctx, &shown, amount, limit);
            if amount == 0 {
                ctx.player
                    .action_bar("Grid delivery unavailable; storage unchanged");
                return;
            }
        }
        Gesture {
            item: shown,
            amount,
            direction: Direction::Withdraw { quick },
        }
    };
    if let Some(net) = auto_network {
        // Use the same current graph that admitted this exact ordinary route,
        // then the unchanged item/provider and player-custody journal.
        gesture.run(
            Backend {
                api,
                world: ctx.world,
                net: &net,
                remote: false,
            },
            ctx,
            session,
        );
        return;
    }
    if let Some(route) = grid.relay() {
        if let Some((net, confirmed)) =
            crate::bridge::relayed::resolve(api, ctx.world, session.site, Some(route))
        {
            let backend = Backend {
                api,
                world: ctx.world,
                net: &net,
                remote: false,
            };
            let moved = relayed::pay(confirmed, &gesture, backend, ctx).unwrap_or_default();
            gesture.finish(
                backend,
                ctx,
                session,
                ItemOutcome {
                    moved,
                    stored: moved,
                    voided: 0,
                    completed: moved != 0,
                },
            );
        }
        // Once opened under a two-card view, never fall back to a different payer.
        return;
    }
    let _ = with_grid_network(
        api,
        ctx.world,
        session.site,
        session.wired_grid,
        |world, net| {
            let backend = Backend {
                api,
                world,
                net,
                remote: session.wired_grid.is_some(),
            };
            gesture.run(backend, ctx, session);
            Some(())
        },
    );
}

pub(crate) fn click(ctx: GhostClick<'_>) {
    dispatch(ctx, false);
}

pub(super) fn dispatch(ctx: GhostClick<'_>, serial: bool) {
    let (Some(api), Ok(_guard)) = (RUNTIME.get().copied(), OPERATIONS.lock()) else {
        return;
    };
    if super::catalogue::catalogue_click(api, &ctx) {
        return;
    }
    let Some(session) = SESSIONS
        .lock()
        .ok()
        .and_then(|all| all.get(&ctx.inventory).cloned())
    else {
        return;
    };
    if ctx.context != ctx.inventory.to_le_bytes() {
        return;
    }
    if !serial && session.grid.as_ref().is_some_and(|grid| grid.serial) {
        // Modified Auto input is never forwarded to a different, deferred
        // topology after its locally admitted view changes.
        if matches!(
            ctx.button,
            moddedmc_api::abi::MENU_CATALOGUE_PREVIEW
                | moddedmc_api::abi::MENU_CATALOGUE_INSERT_ENTIRE
                | moddedmc_api::abi::MENU_CATALOGUE_INSERT_SINGLE
        ) {
            return;
        }
        super::deferred::click(&ctx, session.site);
        return;
    }
    click_inner(api, &ctx, &session);
}

// Shift-clicking inserts only what fits. A matching offhand can merge, but
// an empty offhand is not another main-inventory slot.
fn capacity(ctx: &GhostClick<'_>, item: &Stack, wanted: u32, limit: u32) -> u32 {
    ctx.player
        .with_entity_context(|_, player| {
            let mut inventory: Vec<_> = (0..36)
                .map(|slot| player.player_inventory_stack(slot))
                .collect();
            if let Some(offhand) = player.player_inventory_stack(40) {
                inventory.push(Some(offhand));
            }
            let sample = Stack::parse(&item.with_count(wanted)?)?;
            player_storage::plan_up_to(&inventory, &sample, limit).map(|(_, count)| count)
        })
        .flatten()
        .unwrap_or(0)
}

enum Direction {
    Deposit { slot: Option<u8> },
    Withdraw { quick: bool },
}

struct Gesture {
    item: Stack,
    amount: u32,
    direction: Direction,
}

struct ItemOutcome {
    moved: u32,
    stored: u32,
    voided: u32,
    completed: bool,
}

#[derive(Clone, Copy)]
struct Backend<'n, 'w> {
    api: Runtime,
    world: moddedmc_api::content::World<'w>,
    net: &'n Network,
    remote: bool,
}

impl Gesture {
    fn deposit(item: Stack, slot: Option<u8>, single: bool) -> Self {
        Self {
            amount: if single { 1 } else { item.count },
            item,
            direction: Direction::Deposit { slot },
        }
    }

    fn run(&self, backend: Backend<'_, '_>, ctx: &GhostClick<'_>, session: &Session) {
        let Backend {
            api,
            world,
            net,
            remote,
        } = backend;
        let access = if remote { net.controller } else { session.site };
        if remote && !security_manager::allowed(api, world, access, &ctx.player, Permission::Open) {
            return;
        }
        let insert = matches!(self.direction, Direction::Deposit { .. });
        let (permission, cost, denied) = if insert {
            (
                Permission::Insert,
                Cost::Insert,
                "No permission to insert resources",
            )
        } else {
            (
                Permission::Extract,
                Cost::Extract,
                "No permission to extract resources",
            )
        };
        if !security_manager::allowed(api, world, access, &ctx.player, permission) {
            ctx.player.action_bar(denied);
            return;
        }
        let mut charge = session
            .opened
            .charge(&ctx.player, &session.dimension, session.site, cost);
        if session.opened.wireless() && charge.is_none() {
            return;
        }
        let paid_wireless = session.wired_grid.is_some_and(|wire| wire.wireless());
        let Some(mut targets) = storage_policy::targets(api, world, net, insert) else {
            return;
        };
        let external = if paid_wireless {
            targets.retain(|target| !target.is_interface());
            Vec::new()
        } else {
            transfer::external_connections(world, net, insert)
        };
        let providers = transfer::providers(&external, &targets, insert);
        if paid_wireless
            && remote
            && let (Some(device), Ok(cohort)) = (
                charge.as_ref(),
                containers::require_linked_catalogue_cohort(),
            )
        {
            // Do not fall back after an offered, refused or stale cohort.
            let moved =
                charged_cohort::pay(cohort, self, backend, ctx, session, &providers, device)
                    .unwrap_or_default();
            self.finish(
                backend,
                ctx,
                session,
                ItemOutcome {
                    moved,
                    stored: moved,
                    voided: 0,
                    completed: moved != 0,
                },
            );
            return;
        }
        let Some(other_bank) = session.grid.as_ref().map_or_else(
            || Some(crate::bridge::OutboundStock::default()),
            |grid| grid.scope.targets(api, world, net, insert),
        ) else {
            return;
        };
        let local_external = match session.wired_grid {
            Some(link) if !link.wireless() => {
                let Some(providers) = link.receiver_external(api, ctx.world, insert) else {
                    return;
                };
                providers
            }
            _ => Vec::new(),
        };
        if local_external.is_empty()
            && let Some(outcome) =
                ordinary_item_pair::try_pay(self, backend, ctx, session, &providers, &other_bank)
        {
            self.finish(backend, ctx, session, outcome);
            return;
        }
        let key = autocrafting::Resource::Item(self.item.clone());
        let mut moved = 0;
        let mut stored = 0;
        let mut voided = 0;
        let ready = !insert
            || paid_wireless
            || claim_outputs(
                world,
                net,
                &key,
                self.amount,
                |site, before, replacement, amount| {
                    let change = Change::Entity {
                        site,
                        before,
                        replacement,
                    };
                    if !self.settle(backend, ctx, &mut charge, change, moved, amount) {
                        return false;
                    }
                    moved += amount;
                    true
                },
            );
        let mut apply =
            |current: Backend<'_, '_>, skip, providers: &[transfer::Provider<'_>], foreign| {
                let route = Route {
                    api,
                    world: current.world,
                    actor: ctx.player.name(),
                    skip,
                    providers,
                    insert,
                };
                let remaining = self.amount - moved;
                let mut commit =
                    |change: Change<'_>, part: crate::storage_policy::Moved, _: u32| {
                        self.settle(current, ctx, &mut charge, change, moved, part.accepted)
                            .then_some(())?;
                        moved += part.accepted;
                        // Keep local task notifications about local stock. Remote
                        // autocrafting is a separate topology/settlement surface.
                        if current.remote == remote {
                            stored += part.stored;
                        }
                        voided += part.accepted - part.stored;
                        Some(())
                    };
                if foreign {
                    route.apply_foreign(&self.item, remaining, &mut commit)
                } else if !current.remote
                    && session.opened == crate::Opened::AtBlock
                    && session.wired_grid.is_none()
                {
                    route.apply_catalogue(&self.item, remaining, &mut commit)
                } else {
                    route.apply(&self.item, remaining, &mut commit)
                }
                .is_some()
            };
        let local_skip = (!remote).then_some(session.site);
        let completed = if !ready {
            false
        } else if other_bank.digital.is_empty()
            && other_bank.external.is_empty()
            && local_external.is_empty()
        {
            apply(backend, local_skip, &providers, false)
        } else {
            enum Location {
                Controller,
                Player,
                Linked(crate::bridge::Outbound),
                Foreign(crate::bridge::Outbound),
            }
            let mut scoped = providers
                .into_iter()
                .map(|provider| (Location::Controller, provider))
                .chain(other_bank.digital.iter().map(|target| {
                    (
                        Location::Linked(target.link),
                        transfer::Provider::Digital(&target.target),
                    )
                }))
                .chain(other_bank.external.iter().map(|target| {
                    (
                        Location::Foreign(target.link),
                        transfer::Provider::Physical(target.endpoint, &target.policy),
                    )
                }))
                .chain(local_external.iter().map(|(at, policy)| {
                    (Location::Player, transfer::Provider::Physical(*at, policy))
                }))
                .collect::<Vec<_>>();
            // Stable ties preserve source order within the same provider kind.
            scoped.sort_by_key(|(_, provider)| provider.order(insert));
            scoped.into_iter().all(|(location, provider)| {
                let one = &[provider];
                match (location, one.as_slice()) {
                    (Location::Player, _) => apply(
                        Backend {
                            world: ctx.world,
                            remote: false,
                            ..backend
                        },
                        Some(session.site),
                        one,
                        false,
                    ),
                    (Location::Linked(link), [transfer::Provider::Digital(target)]) => link
                        .with_target(api, world, target.site, |source| {
                            Some(apply(
                                Backend {
                                    world: source,
                                    // On a receiver-side Grid the added bank is
                                    // beside the player, not beside the Controller.
                                    remote: !remote,
                                    ..backend
                                },
                                None,
                                one,
                                false,
                            ))
                        })
                        .unwrap_or(true),
                    (Location::Foreign(link), [transfer::Provider::Physical(at, quoted)]) => link
                        .with_external(api, world, *at, insert, |source, policy| {
                            if policy.priority(insert) != quoted.priority(insert) {
                                return Some(false);
                            }
                            Some(apply(
                                Backend {
                                    world: source,
                                    remote: true,
                                    ..backend
                                },
                                None,
                                &[transfer::Provider::Physical(*at, policy)],
                                true,
                            ))
                        })
                        .unwrap_or(true),
                    (Location::Controller, _) => apply(backend, local_skip, one, false),
                    (Location::Linked(_) | Location::Foreign(_), _) => false,
                }
            })
        };
        self.finish(
            backend,
            ctx,
            session,
            ItemOutcome {
                moved,
                stored,
                voided,
                completed,
            },
        );
    }

    fn finish(
        &self,
        backend: Backend<'_, '_>,
        ctx: &GhostClick<'_>,
        session: &Session,
        outcome: ItemOutcome,
    ) {
        let Backend {
            api, world, net, ..
        } = backend;
        let ItemOutcome {
            moved,
            stored,
            voided,
            completed,
        } = outcome;
        if matches!(self.direction, Direction::Deposit { .. }) {
            let key = autocrafting::Resource::Item(self.item.clone());
            notify_inserted(world, net, &key, stored);
            ctx.player
                .action_bar(&format!("Deposited {moved} items ({voided} voided)"));
        } else if moved > 0 {
            ctx.player
                .action_bar(&format!("Requested {moved} {}", self.item.id));
        } else if completed {
            ctx.player
                .action_bar("No extractable storage has this item");
        } else {
            ctx.player
                .action_bar("Grid delivery unavailable; storage unchanged");
        }
        let mut next = session.clone();
        if let Some(grid) = &mut next.grid {
            if session
                .opened
                .discharged(&ctx.player, &session.dimension, session.site)
            {
                // Reopening an inactive view would also collect the new cursor stack.
                grid.visible = Default::default();
                next.shown.fill(None);
            } else {
                grid.restock(api, world, net, &mut next.page, &mut next.shown);
            }
            super::publish(api, ctx.world, ctx.inventory, next);
        }
    }

    // Each accepted part advances the exact slot or cursor image. All later
    // parts recheck the paid device without charging the same gesture again.
    fn settle(
        &self,
        backend: Backend<'_, '_>,
        ctx: &GhostClick<'_>,
        charge: &mut Option<Charge>,
        change: Change<'_>,
        previous: u32,
        count: u32,
    ) -> bool {
        let trace_ordinary_cursor = !backend.remote
            && ctx.cursor.is_none()
            && matches!(ctx.button, 0 | 1)
            && matches!(self.direction, Direction::Withdraw { quick: false })
            && matches!(&change, Change::Entity { .. });
        let Some(moved) = native_stack(&self.item, count) else {
            if trace_ordinary_cursor {
                moddedmc_api::info(&format!(
                    "RS_AUTOPICK_DIAG native_stack_refused button={} amount={} part={} previous={}",
                    ctx.button, self.amount, count, previous,
                ));
            }
            return false;
        };
        let mut cursor = ctx.cursor.unwrap_or_default();
        let image;
        let end = match self.direction {
            Direction::Deposit { slot } => {
                let Some(source) = native_stack(&self.item, self.item.count - previous) else {
                    return false;
                };
                image = source;
                if let Some(slot) = slot {
                    if charge.as_ref().is_some_and(|c| c.slot == u32::from(slot)) {
                        return false;
                    }
                    CatalogueEnd::FromSlot(slot, &image)
                } else {
                    cursor = &image;
                    CatalogueEnd::FromCursor
                }
            }
            Direction::Withdraw { quick: true } => CatalogueEnd::ToInventory,
            Direction::Withdraw { quick: false } => {
                if previous != 0 {
                    let Some(current) = native_stack(&self.item, previous) else {
                        return false;
                    };
                    image = current;
                    cursor = &image;
                }
                CatalogueEnd::ToCursor
            }
        };
        let view = CatalogueView {
            player: &ctx.player,
            menu: (backend.api.matrix_kind, ctx.inventory),
            cursor,
        };
        if backend.remote {
            if let Some(device_charge) = charge.as_ref() {
                // One exact owned cell and the physical device must pay together.
                // Do not partially pay a multi-bank gesture or use the free route
                // if this host does not admit the charged transaction.
                let (Ok(transfer), containers::LinkedItemEnd::Content(cell)) = (
                    containers::require_linked_catalogue_device(),
                    change.storage(),
                ) else {
                    return false;
                };
                if previous != 0
                    || count != self.amount
                    || !transfer.transfer(
                        backend.world,
                        view,
                        cell,
                        &moved,
                        end,
                        player_storage::device(device_charge),
                    )
                {
                    return false;
                }
                player_storage::paid(charge);
                return true;
            }
            return linked_delivery(backend.world, view, change, &moved, end, count);
        }
        let accepted = backend.api.catalogue_transfer.transfer(
            ctx.world,
            view,
            change.storage(),
            &moved,
            end,
            charge.as_ref().map(player_storage::device),
        );
        if accepted {
            player_storage::paid(charge);
        }
        if trace_ordinary_cursor {
            moddedmc_api::info(&format!(
                "RS_AUTOPICK_DIAG host_catalogue_accepted={} button={} amount={} part={} previous={}",
                accepted, ctx.button, self.amount, count, previous,
            ));
        }
        accepted
    }
}

/// The existing cross-dimensional menu settlement compares the source cell,
/// the same-save player and the exact currently open view together.
fn linked_delivery(
    source: moddedmc_api::content::World<'_>,
    view: CatalogueView<'_>,
    change: Change<'_>,
    moved: &[u8],
    end: CatalogueEnd<'_>,
    count: u32,
) -> bool {
    let (Ok(transfer), Ok(count)) = (
        containers::require_linked_inventory_transfer(),
        u8::try_from(count),
    ) else {
        return false;
    };
    let from = match &end {
        CatalogueEnd::FromSlot(slot, stack) => Some((*slot, *stack)),
        _ => None,
    };
    let insert = matches!(end, CatalogueEnd::FromCursor | CatalogueEnd::FromSlot(..));
    let quick = matches!(end, CatalogueEnd::ToInventory);
    match change.storage() {
        containers::LinkedItemEnd::Content(cell) if insert => {
            transfer.content.deposit(source, view, cell, count, from)
        }
        containers::LinkedItemEnd::Content(cell) => {
            transfer.content.withdraw(source, view, cell, moved, quick)
        }
        containers::LinkedItemEnd::Native {
            position,
            state,
            slot,
            face,
            expected,
        } if insert => transfer.deposit.deposit(
            source,
            view.player,
            view.menu,
            NativeSlotCredit {
                position,
                state,
                slot,
                face,
                count,
                expected,
            },
            view.cursor,
            from,
        ),
        containers::LinkedItemEnd::Native {
            position,
            state,
            slot,
            face,
            expected,
        } => transfer.withdraw.withdraw(
            source,
            view.player,
            view.menu,
            NativeSlotDebit {
                position,
                state,
                slot,
                face,
                count,
                expected,
            },
            view.cursor,
            quick,
        ),
    }
}
