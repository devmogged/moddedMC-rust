//! Refined Storage 3.2.1 Grid queries over a viewer's exact resource list.
pub(super) mod catalogue;
mod clicks;
pub(super) mod deferred;
mod history;
pub(super) use clicks::click;
mod query;

use super::{
    Control, NEXT, Network, OPERATIONS, PREVIOUS, Player, REQUEST, RUNTIME, Request, Runtime,
    SESSIONS, Stack, World, blocks, craftable, current_block, decorated, disk, fluid_storage,
    grid_preferences::Preferences, indicator, matrix, matrix_menu, monitor, same_view,
    security_manager, stack, storage_policy, visible_stacks,
};
use moddedmc_api::native_screen;
use query::{Field, Query};
use std::{collections::HashMap, sync::Arc};

/// Extra digital providers on the remote wire of an ordinary block Grid.
#[derive(Clone, Copy)]
pub(super) enum StockScope {
    Local,
    Source,
    Receiver(crate::bridge::WiredGrid),
    // The flag is true only for an ordinary (not Creative or Monitor) handheld.
    PaidWireless(crate::bridge::WiredGrid, bool),
    Relayed(crate::bridge::relayed::Route),
}

impl StockScope {
    fn targets(
        self,
        api: Runtime,
        world: World<'_>,
        net: &Network,
        insert: bool,
    ) -> Option<crate::bridge::OutboundStock> {
        match self {
            Self::Local | Self::Relayed(_) => Some(crate::bridge::OutboundStock::default()),
            Self::PaidWireless(link, _) => {
                // Older hosts can only debit Controller-side owned cells.
                let digital =
                    if moddedmc_api::containers::require_linked_catalogue_device_split().is_ok() {
                        link.receiver_targets(api)?
                    } else {
                        Vec::new()
                    };
                Some(crate::bridge::OutboundStock {
                    digital,
                    external: Vec::new(),
                })
            }
            Self::Source => crate::bridge::outbound_grid_stock(api, world, net, insert),
            Self::Receiver(link) => Some(crate::bridge::OutboundStock {
                digital: link.receiver_targets(api)?,
                external: Vec::new(),
            }),
        }
    }
}

#[derive(Clone)]
pub(super) struct Grid {
    preferences: Preferences,
    visible: Arc<[Request]>,
    start: usize,
    capacity: usize,
    scope: StockScope,
    history_scope: bool,
    pub query: String,
    pub(crate) serial: bool,
}

impl Grid {
    pub fn new(
        preferences: Preferences,
        start: usize,
        capacity: usize,
        scope: StockScope,
        history_scope: bool,
        controls: &mut Vec<Control>,
    ) -> Self {
        // Managed controls stay installed through edits, even across an empty result.
        controls.extend((0..capacity).map(|index| Control {
            slot: (start + index) as u8,
            tag: REQUEST + index as u64,
        }));
        controls.push(Control {
            slot: 45,
            tag: PREVIOUS,
        });
        controls.push(Control {
            slot: 53,
            tag: NEXT,
        });
        Self {
            preferences,
            visible: Arc::from([]),
            start,
            capacity,
            scope,
            history_scope,
            query: String::new(),
            serial: false,
        }
    }

    pub(super) fn relay(&self) -> Option<crate::bridge::relayed::Route> {
        match self.scope {
            StockScope::Relayed(route) => Some(route),
            _ => None,
        }
    }

    pub(super) fn samples(&self) -> u64 {
        ((1u64 << self.capacity) - 1) << self.start
    }

    pub fn get(&self, index: usize) -> Option<&Request> {
        self.visible.get(index)
    }

    pub(super) fn restock(
        &mut self,
        api: Runtime,
        world: World<'_>,
        net: &Network,
        page: &mut usize,
        slots: &mut [Option<Vec<u8>>],
    ) {
        if let Some(resources) = resources(
            api,
            world,
            net,
            self.preferences,
            &self.query,
            self.scope,
            self.history_scope,
        ) {
            let query = std::mem::take(&mut self.query);
            self.draw(resources, &query, page, slots);
        }
    }

    pub fn draw(
        &mut self,
        resources: Resources,
        input: &str,
        page: &mut usize,
        slots: &mut [Option<Vec<u8>>],
    ) -> (usize, usize) {
        self.query = input.into();
        self.serial = resources.serial;
        let requests = resources.requests;
        let count = requests.len();
        let pages = count.max(1).div_ceil(self.capacity);
        *page = (*page).min(pages - 1);
        self.visible = requests
            .into_iter()
            .skip(*page * self.capacity)
            .take(self.capacity)
            .collect();
        for (index, out) in slots[self.start..self.start + self.capacity]
            .iter_mut()
            .enumerate()
        {
            *out = self.get(index).and_then(|record| {
                if record.total == 0 {
                    let mut craftable = record.sample.clone();
                    craftable.count = 1;
                    decorated(&craftable, None, &[], true)
                } else {
                    record.sample.with_count(record.total.min(64) as u32)
                }
            });
        }
        slots[45] = (*page > 0).then(|| indicator("minecraft:arrow")).flatten();
        slots[53] = (*page + 1 < pages)
            .then(|| indicator("minecraft:arrow"))
            .flatten();
        if self.history_scope {
            // Only this ordinary Grid's existing read-only sorting control.
            // Never decorate the actual catalogue samples used for payment.
            slots[51] = history::marker(self.preferences.sort, &self.visible, resources.history);
        }
        (count, pages)
    }
}

pub(super) struct Resources {
    pub requests: Vec<Request>,
    serial: bool,
    history: history::ViewHistory,
}

/// Read fresh stock for every edit and retain only the displayed page in a session.
pub(super) fn resources(
    api: Runtime,
    world: World<'_>,
    net: &Network,
    preferences: Preferences,
    input: &str,
    scope: StockScope,
    history_scope: bool,
) -> Option<Resources> {
    let owned_only = matches!(scope, StockScope::PaidWireless(..) | StockScope::Relayed(_));
    let mut view_history = history::ViewHistory::default();
    let mut stacks = if history::ordinary(net, scope, history_scope) {
        let (stocks, observed) = history::owned_stock(api, world, net)?;
        view_history = observed;
        stocks
    } else if owned_only {
        // These guarded catalogue routes advertise only their own digital stock.
        // Do not borrow a foreign handler even to advertise a stock row.
        let mut entries = Vec::new();
        for target in storage_policy::targets(api, world, net, false)? {
            if target.is_interface() {
                continue;
            }
            for record in target.records(world)? {
                if entries.len() >= 5000 {
                    return None;
                }
                entries.push((record.sample, record.count));
            }
        }
        entries
    } else {
        visible_stacks(api, world, net)?
    };
    if let StockScope::Receiver(link) = scope {
        link.observe_receiver(|local| {
            let external = link.receiver_external(api, local, false)?;
            let mut complete = true;
            super::visit_external_stock(api, local, &external, |sample, count| {
                if stacks.len() >= 5000 {
                    complete = false;
                    return false;
                }
                stacks.push((sample.clone(), count));
                true
            })?;
            complete.then_some(())
        })??;
    }
    let other = scope.targets(api, world, net, false)?;
    // Even if a future route can resolve extra providers, no local-only
    // detailed history may claim a row which includes any foreign stock.
    if !other.digital.is_empty() || !other.external.is_empty() {
        view_history = history::ViewHistory::default();
    }
    let serial = (matches!(scope, StockScope::Source) && deferred::local_registered(world, net))
        || (moddedmc_api::containers::require_snapshot_item_plans().is_ok()
            && other.needs_registered_view());
    let mut history = Vec::new();
    for remote in other.external {
        remote.link.observe(|source| {
            super::item_exchange::foreign_stock(
                api,
                source,
                remote.endpoint,
                &remote.policy,
                |item| {
                    if stacks.len() >= 5000 {
                        return None;
                    }
                    stacks.push((item.clone(), u64::from(item.count)));
                    Some(())
                },
            )
        })??;
    }
    for remote in other.digital {
        remote.link.observe(|source| {
            for record in remote.target.records(source)? {
                if stacks.len() >= 5000 {
                    return None;
                }
                stacks.push((record.sample, record.count));
            }
            if preferences.sort == stack::Sort::LastModified {
                history.extend(remote.target.tracked(source)?);
            }
            Some(())
        })??;
    }
    let mut requests = stack::aggregate_counts(stacks);
    // The Grid also lists what the network's patterns make, stored or not.
    let craftable = if !owned_only {
        craftable(api, world, net)
    } else if let StockScope::PaidWireless(link, true) = scope {
        link.observe_receiver(|local| {
            link.ordinary_wireless_orders(api, local, world, net)
                .map(|orders| {
                    super::craftable_patterns(super::patterns_admitted(api, world, &orders, true))
                })
        })
        .flatten()
        .unwrap_or_default()
    } else {
        Vec::new()
    };
    for output in &craftable {
        if !requests
            .iter()
            .any(|record| record.sample.same_item(output))
        {
            requests.push(Request {
                sample: output.clone(),
                total: 0,
                last_modified: 0,
                registry_id: None,
            });
        }
    }
    let view = preferences.view;
    requests.retain(|record| {
        view.accepts(
            craftable
                .iter()
                .any(|output| output.same_item(&record.sample)),
        )
    });
    filter_items(api, &mut requests, input);
    if preferences.sort == stack::Sort::LastModified {
        if let Some(local) = view_history.tracked.as_ref() {
            // Local records and tracker were captured together. The previous
            // timestamp order is the exact max for each matching sample.
            sort_items(api, &mut requests, preferences, local);
        } else {
            for target in storage_policy::targets(api, world, net, true)? {
                history.extend(target.tracked(world)?);
            }
            sort_items(api, &mut requests, preferences, &history);
        }
    } else {
        sort_items(api, &mut requests, preferences, &history);
    }
    Some(Resources {
        requests,
        serial,
        history: view_history,
    })
}

pub(super) fn sort_items(
    api: Runtime,
    requests: &mut [Request],
    preferences: Preferences,
    history: &[disk::Tracked],
) {
    let (sort, direction) = (preferences.sort, preferences.direction);
    if sort == stack::Sort::Id {
        for request in requests.iter_mut() {
            request.registry_id = api.stacks.registry_id(&request.sample.id);
        }
    }
    if sort == stack::Sort::LastModified {
        let mut tracked: HashMap<&str, Vec<&disk::Tracked>> = HashMap::new();
        for entry in history {
            tracked.entry(&entry.sample.id).or_default().push(entry);
        }
        for request in requests.iter_mut() {
            request.last_modified = tracked
                .get(request.sample.id.as_str())
                .into_iter()
                .flatten()
                .filter(|entry| entry.sample.same_item(&request.sample))
                .map(|entry| entry.time)
                .max()
                .unwrap_or(0);
        }
    }
    stack::sort_requests(requests, sort, direction, api.text);
}

fn mod_matches(resource: &str, value: &str) -> bool {
    let id = resource.split_once(':').map_or("", |(id, _)| id);
    id.contains(value) || id.replace('_', " ").contains(value)
}

fn tag_paths(api: Runtime, registry: &str, id: &str) -> Vec<String> {
    api.tags
        .and_then(|tags| tags.memberships(registry, id))
        .unwrap_or_default()
        .into_iter()
        .filter_map(|name| name.split_once(':').map(|(_, path)| path.to_owned()))
        .collect()
}

pub(super) fn filter_fluids(api: Runtime, records: &mut Vec<fluid_storage::Record>, input: &str) {
    if input.is_empty() {
        return;
    }
    let Some(query) = Query::parse(input) else {
        records.clear();
        return;
    };
    // GridQueryParser compares the repository's raw amount. Fabric's
    // PlatformImpl.getBucketAmount() is 81,000, the native disk stores mB.
    const UNITS_PER_MB: u64 = 81_000 / fluid_storage::BUCKET;
    let mut tags = HashMap::new();
    records.retain(|record| {
        let mut name = None;
        let resource = &record.resource;
        query.matches(
            record.amount.saturating_mul(UNITS_PER_MB),
            &mut |field, value| match field {
                Field::Name | Field::Tooltip => name
                    .get_or_insert_with(|| resource.name(api).to_lowercase())
                    .contains(value),
                Field::Mod => mod_matches(&resource.id, value),
                Field::Tag => tags
                    .entry(resource.id.clone())
                    .or_insert_with(|| tag_paths(api, "fluid", &resource.id))
                    .iter()
                    .any(|tag| tag.contains(value)),
            },
        )
    });
}

pub(super) fn filter_items(api: Runtime, requests: &mut Vec<Request>, input: &str) {
    if input.is_empty() {
        return;
    }
    let Some(query) = Query::parse(input) else {
        requests.clear();
        return;
    };
    let mut tags = HashMap::new();
    requests.retain(|record| matches_item(api, &query, &record.sample, record.total, &mut tags));
}

fn matches_item(
    api: Runtime,
    query: &Query,
    stack: &Stack,
    count: u64,
    tags: &mut HashMap<String, Vec<String>>,
) -> bool {
    let mut names = None;
    let mut tooltip = None;
    query.matches(count, &mut |field, value| match field {
        Field::Name => {
            let (hover, original) = names.get_or_insert_with(|| {
                let name = api
                    .text
                    .resolve(&stack.raw, false)
                    .unwrap_or_else(|| stack.sort_name());
                let original = stack
                    .key
                    .contains_key("components")
                    .then(|| Stack::of(&stack.id))
                    .flatten()
                    .and_then(|plain| api.text.resolve(&plain.raw, false));
                (
                    name.trim().to_lowercase(),
                    original.map(|name| name.trim().to_lowercase()),
                )
            });
            hover.contains(value) || original.as_ref().is_some_and(|name| name.contains(value))
        }
        Field::Mod => mod_matches(&stack.id, value),
        Field::Tag => tags
            .entry(stack.id.clone())
            .or_insert_with(|| {
                let mut names = tag_paths(api, "item", &stack.id);
                if api.stacks.info(&stack.raw).is_some_and(|info| info.block) {
                    names.extend(tag_paths(api, "block", &stack.id));
                }
                names
            })
            .iter()
            .any(|tag| tag.contains(value)),
        Field::Tooltip => tooltip
            .get_or_insert_with(|| {
                let text = api.text.resolve(&stack.raw, true).unwrap_or_default();
                if text.is_empty() {
                    text
                } else {
                    format!("{}\n{}", text.to_lowercase(), stack.id)
                }
            })
            .contains(value),
    })
}

pub(super) fn attach(api: Runtime, player: &Player<'_>, id: u64, query: &str) {
    native_screen::search_input(player, api.matrix_kind, id, 256, query, submit);
}

fn submit(world: World<'_>, player: &Player<'_>, id: u64, text: &str) {
    let (Some(api), Ok(_guard)) = (RUNTIME.get().copied(), OPERATIONS.lock()) else {
        return;
    };
    if let Some(session) = SESSIONS.lock().ok().and_then(|all| all.get(&id).cloned())
        && session.grid.as_ref().is_some_and(|grid| grid.serial)
    {
        deferred::search(player, world, session.site, id, text);
        return;
    }
    refresh(api, world, player, id, text);
}

pub(super) fn current(
    api: Runtime,
    world: World<'_>,
    player: &Player<'_>,
    session: &super::Session,
) -> Option<moddedmc_api::content::EntitySnapshot> {
    if !session.can_interact(api, world, player) {
        return None;
    }
    let snapshot = world.entity_snapshot(session.site)?;
    if snapshot.incarnation != session.incarnation
        || !blocks::same_view_state(api.content, session.state, snapshot.state)
        || !same_view(session.block, &session.snapshot, &snapshot.nbt)
        || !current_block(api, world, session.site, session.block)
        || !security_manager::can_open(api, world, session.site, session.block, player)
    {
        return None;
    }
    Some(snapshot)
}

pub(super) fn refresh(api: Runtime, world: World<'_>, player: &Player<'_>, id: u64, text: &str) {
    let Some(mut session) = SESSIONS.lock().ok().and_then(|all| all.get(&id).cloned()) else {
        catalogue::submit(api, world, player, id, text);
        return;
    };
    if current(api, world, player, &session).is_none() {
        return;
    }
    let Some(grid) = session.grid.as_mut() else {
        return;
    };
    let relay = grid.relay();
    let Some(resources) = crate::with_item_grid_network(
        api,
        world,
        session.site,
        session.wired_grid,
        relay,
        |source, net| {
            if (session.wired_grid.is_some() || relay.is_some())
                && !security_manager::allowed(
                    api,
                    source,
                    net.controller,
                    player,
                    security_manager::Permission::Open,
                )
            {
                return None;
            }
            resources(
                api,
                source,
                net,
                grid.preferences,
                text,
                grid.scope,
                grid.history_scope,
            )
        },
    ) else {
        return;
    };
    session.page = 0;
    grid.draw(resources, text, &mut session.page, &mut session.shown);
    publish(api, world, id, session);
}

pub(super) fn publish(api: Runtime, world: World<'_>, id: u64, session: super::Session) -> bool {
    let access = if session.matrix.is_some() {
        matrix_menu::access()
    } else {
        monitor::access().to_vec()
    };
    if api
        .managed
        .mutate(world, api.matrix_kind, id, &access, &session.shown, || {
            session.matrix.as_ref().is_none_or(|saved| {
                matrix::load(world, session.site).is_some_and(|(current, _)| current.same(saved))
            })
        })
        && let Ok(mut sessions) = SESSIONS.lock()
        && let Some(open) = sessions.get_mut(&id)
    {
        *open = session;
        return true;
    }
    false
}
