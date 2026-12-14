//! Refined Storage 3.2.1 Grid queries over a viewer's exact resource list.
mod query;

use super::{
    Control, NEXT, OPERATIONS, PREVIOUS, Player, REQUEST, RUNTIME, Request, Runtime, SESSION_TTL,
    SESSIONS, Stack, World, blocks, current_block, decorated, graph, indicator, matrix,
    matrix_menu, monitor, same_view, security_manager,
};
use moddedmc_api::native_screen;
use query::{Field, Query};
use std::{collections::HashMap, sync::Arc};

#[derive(Clone)]
pub(super) struct Grid {
    stock: Arc<[Request]>,
    visible: Vec<usize>,
    start: usize,
    capacity: usize,
    pub query: String,
}

impl Grid {
    pub fn new(
        stock: Vec<Request>,
        start: usize,
        capacity: usize,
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
            stock: stock.into(),
            visible: Vec::new(),
            start,
            capacity,
            query: String::new(),
        }
    }

    pub fn get(&self, index: usize) -> Option<&Request> {
        self.stock.get(*self.visible.get(index)?)
    }

    pub fn draw(
        &mut self,
        api: Runtime,
        input: &str,
        page: &mut usize,
        slots: &mut [Option<Vec<u8>>],
    ) -> (usize, usize) {
        self.query = input.into();
        let query = Query::parse(input);
        let mut tags = HashMap::new();
        let matches = self
            .stock
            .iter()
            .enumerate()
            .filter_map(|(index, request)| {
                let found = input.is_empty()
                    || query.as_ref().is_some_and(|q| {
                        matches_item(api, q, &request.sample, request.total, &mut tags)
                    });
                found.then_some(index)
            })
            .collect::<Vec<_>>();
        let pages = matches.len().max(1).div_ceil(self.capacity);
        *page = (*page).min(pages - 1);
        self.visible = matches
            .iter()
            .skip(*page * self.capacity)
            .take(self.capacity)
            .copied()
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
        (matches.len(), pages)
    }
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
        Field::Mod => {
            let id = stack.id.split_once(':').map_or("", |(id, _)| id);
            id.contains(value) || id.replace('_', " ").contains(value)
        }
        Field::Tag => tags
            .entry(stack.id.clone())
            .or_insert_with(|| {
                let Some(tags) = api.tags else {
                    return Vec::new();
                };
                let mut names = tags.memberships("item", &stack.id).unwrap_or_default();
                if api.stacks.info(&stack.raw).is_some_and(|info| info.block) {
                    names.extend(tags.memberships("block", &stack.id).unwrap_or_default());
                }
                names
                    .into_iter()
                    .filter_map(|name| name.split_once(':').map(|(_, path)| path.to_owned()))
                    .collect()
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
    let Some(mut session) = SESSIONS.lock().ok().and_then(|all| all.get(&id).cloned()) else {
        return;
    };
    let Some(grid) = session.grid.as_mut() else {
        return;
    };
    let Some(snapshot) = world.entity_snapshot(session.site) else {
        return;
    };
    if session.owner != player.name()
        || security_manager::player_uuid(player) != session.owner_uuid
        || world.dimension_id() != Some(session.dimension.as_str())
        || moddedmc_api::tick_count().saturating_sub(session.created) > SESSION_TTL
        || snapshot.incarnation != session.incarnation
        || !blocks::same_view_state(api.content, session.state, snapshot.state)
        || !same_view(session.block, &session.snapshot, &snapshot.nbt)
        || !current_block(api, world, session.site, session.block)
        || graph(api, world, session.site).is_err()
        || !security_manager::can_open(api, world, session.site, session.block, player)
    {
        return;
    }
    session.page = 0;
    grid.draw(api, text, &mut session.page, &mut session.shown);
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
    }
}
