//! DefaultNetworkWidget filters the full list before sorting and paging.
use crate::{
    Listing, Network, OPERATIONS, RUNTIME, Runtime, SESSION_TTL, SESSIONS, craft, inventory, live,
    panel::Shape,
    show_catalogue,
    stack::{self, Request, Sort},
};
use moddedmc_api::{Player, content::World, inventory_menu::MenuKind, native_screen};

use std::sync::Arc;

#[derive(Clone, Default)]
pub(super) struct Page {
    pub index: usize,
    pub query: String,
    pub shape: Option<Shape>,
}

impl Page {
    pub fn load(
        &mut self,
        api: Runtime,
        world: World<'_>,
        net: &Network,
        sorting: Listing,
        capacity: usize,
        terminal: bool,
    ) -> Option<(Arc<[Request]>, usize)> {
        let store = live(api, world);
        let entries = if terminal {
            inventory::terminal_list(&store, net)
        } else {
            inventory::linked_list(&store, net)
        }?;
        let all = stack::aggregate(
            entries
                .into_iter()
                .map(|entry| (entry.item, entry.available)),
        );
        let query = self.query.to_lowercase();
        let mut tag_hits = std::collections::HashMap::new();
        let mut matched: Vec<_> = all
            .into_iter()
            .filter_map(|request| {
                let item = &request.sample;
                let namespace = item.id.split_once(':')?.0;
                let mut name = None;
                let matches = if query.is_empty() {
                    true
                } else if let Some(value) = query.strip_prefix('@') {
                    namespace.contains(value)
                } else if let Some(value) = query.strip_prefix('$') {
                    *tag_hits.entry(item.id.clone()).or_insert_with(|| {
                        api.tags
                            .memberships("item", &item.id)
                            .is_some_and(|tags| tags.join(" ").contains(value))
                    })
                } else if let Some(value) = query.strip_prefix('#') {
                    api.text
                        .resolve(&item.raw, true)?
                        .replace('\n', " ")
                        .trim()
                        .to_lowercase()
                        .contains(value)
                } else {
                    let label = api.text.resolve(&item.raw, false)?.to_lowercase();
                    let matches = label.contains(&query);
                    name = Some(label);
                    matches
                };
                if !matches {
                    return None;
                }
                let key = match sorting.mode {
                    Sort::Name => name.unwrap_or_else(|| {
                        api.text
                            .resolve(&item.raw, false)
                            .unwrap_or_else(|| item.id.clone())
                            .to_lowercase()
                    }),
                    Sort::Mod => namespace.to_owned(),
                    Sort::Amount => String::new(),
                };
                Some((key, request))
            })
            .collect();

        // Java reverses the operands only for AMOUNT. The stable sort keeps
        // the aggregate's deterministic item/component order for equal keys.
        matched.sort_by(|(left, a), (right, b)| {
            let order = match sorting.mode {
                Sort::Amount => b.total.cmp(&a.total),
                _ => left.cmp(right),
            };
            if sorting.descending {
                order.reverse()
            } else {
                order
            }
        });
        // The companion scrolls by one row. The chest fallback turns whole pages.
        let (capacity, stride) = self.shape.map_or((capacity, capacity), Shape::window);
        let pages = 1 + matched.len().saturating_sub(capacity).div_ceil(stride);
        self.index = self.index.min(pages - 1);
        let visible = matched
            .into_iter()
            .skip(self.index * stride)
            .take(capacity)
            .map(|(_, request)| request)
            .collect();
        Some((visible, pages))
    }
}

pub fn attach(player: &Player<'_>, kind: MenuKind, id: u64, query: &str) {
    native_screen::search_input(player, kind, id, 30, query, submit);
}

pub fn attach_number(player: &Player<'_>, kind: MenuKind, id: u64, digits: u16, value: &str) {
    native_screen::search_input(player, kind, id, digits, value, submit);
}

fn submit(world: World<'_>, player: &Player<'_>, id: u64, query: &str) {
    let (Some(api), Ok(_guard)) = (RUNTIME.get().copied(), OPERATIONS.lock()) else {
        return;
    };
    let session = SESSIONS
        .lock()
        .ok()
        .and_then(|sessions| sessions.get(&id).cloned());
    let Some(session) = session else {
        return craft::search(api, world, player, id, query);
    };
    if session.owner != player.name()
        || world.dimension_id() != Some(session.dimension.as_str())
        || moddedmc_api::tick_count().saturating_sub(session.created) > SESSION_TTL
        || session
            .remote
            .as_ref()
            .is_some_and(|item| !item.present(player))
    {
        return;
    }
    if session.filter_id.is_some() {
        return crate::filter_panel::edit(world, player, id, &session, query);
    }
    let _ = crate::terminal_open::search(
        player,
        world,
        session.site,
        session.remote.as_ref(),
        id,
        query,
    );
}

pub(super) fn settle_catalogue(
    world: World<'_>,
    source: World<'_>,
    player: &Player<'_>,
    id: u64,
    query: &str,
) {
    let Ok(_guard) = OPERATIONS.lock() else {
        return;
    };
    let Some(session) = SESSIONS
        .lock()
        .ok()
        .and_then(|sessions| sessions.get(&id).cloned())
    else {
        return;
    };
    if session.filter_id.is_some()
        || session.owner != player.name()
        || world.dimension_id() != Some(session.dimension.as_str())
        || session
            .remote
            .as_ref()
            .is_some_and(|item| !item.present(player))
    {
        return;
    }
    show_catalogue(
        player,
        crate::CatalogueWorlds {
            viewer: world,
            source,
        },
        session.site,
        Page {
            index: 0,
            query: query.into(),
            shape: session.page.shape,
        },
        session.remote,
        Some((session.incarnation, session.block_state)),
        Some(id),
    );
}
