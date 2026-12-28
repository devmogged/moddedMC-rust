//! Refined Storage 3.2.1 shows the last actual result for each scheduled
//! Exporter filter. This is transient UI state, never a saved machine edit.
use crate::{
    MENU_SLOTS, Runtime, SESSIONS, Stack,
    autocrafting::Resource,
    decorated,
    network::Role,
    request::EnsureResult,
    same_view,
    transfer::{FILTER_SLOTS, Port},
};
use moddedmc_api::{
    Pos,
    content::{self, ContentEvent, World},
};
use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Status {
    #[default]
    Neutral,
    Exported,
    Refused,
    Missing,
    Crafting,
    CraftingMissing,
}

impl Status {
    pub(crate) fn from_request(result: EnsureResult) -> Self {
        match result {
            EnsureResult::Unavailable => Self::Missing,
            EnsureResult::Active => Self::Crafting,
            EnsureResult::MissingResources => Self::CraftingMissing,
        }
    }

    pub(crate) fn exported(self) -> bool {
        self == Self::Exported
    }

    fn display(self) -> Option<Vec<u8>> {
        let (id, label) = match self {
            Self::Neutral | Self::Exported => return None,
            Self::Refused => (
                "minecraft:orange_stained_glass_pane",
                "Destination does not accept resource",
            ),
            Self::Missing => ("minecraft:red_stained_glass_pane", "Resource missing"),
            Self::Crafting => ("minecraft:crafting_table", "Autocrafting was started"),
            Self::CraftingMissing => (
                "minecraft:yellow_stained_glass_pane",
                "Autocrafting missing resources",
            ),
        };
        decorated(&Stack::of(id)?, Some(label), &[], false)
    }
}

pub(crate) type Changes = [Option<Status>; FILTER_SLOTS];
pub(crate) static HAS_VIEWS: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
struct History {
    incarnation: u64,
    tasks: Vec<(Resource, Status)>,
}

fn resources(policy: &Port) -> impl Iterator<Item = Option<Resource>> + '_ {
    policy
        .filters
        .iter()
        .zip(&policy.fluid_filters)
        .map(|(item, fluid)| {
            if !policy.allowlist {
                None
            } else if let Some(fluid) = fluid {
                Some(Resource::Fluid(fluid.clone()))
            } else {
                item.as_ref().cloned().map(Resource::Item)
            }
        })
}

impl History {
    fn reconcile(&mut self, incarnation: u64, policy: &Port) {
        let mut index = 0;
        for resource in resources(policy).flatten() {
            if let Some((prior, status)) = self.tasks.get_mut(index) {
                if incarnation != self.incarnation || *prior != resource {
                    *prior = resource;
                    *status = Status::Neutral;
                }
            } else {
                self.tasks.push((resource, Status::Neutral));
            }
            index += 1;
        }
        self.tasks.truncate(index);
        self.incarnation = incarnation;
    }
}

type Histories = HashMap<String, HashMap<Pos, History>>;
static HISTORY: LazyLock<Mutex<Histories>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn observe_events(api: Runtime, dimension: &str, events: &[ContentEvent]) {
    let Ok(mut all) = HISTORY.lock() else { return };
    let Some(sites) = all.get_mut(dimension) else {
        return;
    };
    for event in events {
        if matches!(
            event.reason,
            content::UNLOADED | content::MOVED_STATE_CHANGED
        ) || !crate::blocks::node(api.content, event.state)
            .is_some_and(|node| node.role == Role::Exporter)
        {
            sites.remove(&event.position);
        }
    }
}

fn with_history<R>(dimension: &str, site: Pos, visit: impl FnOnce(&mut History) -> R) -> Option<R> {
    let mut all = HISTORY.lock().ok()?;
    let sites = if let Some(sites) = all.get_mut(dimension) {
        sites
    } else {
        all.entry(dimension.to_owned()).or_default()
    };
    Some(visit(sites.entry(site).or_default()))
}

pub(crate) fn render(
    world: World<'_>,
    site: Pos,
    incarnation: u64,
    port: &Port,
    slots: &mut [Option<Vec<u8>>],
) {
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let icons = with_history(dimension, site, |history| {
        history.reconcile(incarnation, port);
        let mut task = history.tasks.iter();
        resources(port)
            .map(|resource| resource.and_then(|_| task.next()?.1.display()))
            .collect::<Vec<_>>()
    });
    if let Some(icons) = icons {
        for (slot, icon) in slots[9..18].iter_mut().zip(icons) {
            *slot = icon;
        }
    }
}

pub(crate) fn publish(api: Runtime, world: World<'_>, site: Pos, changes: Changes) {
    if changes.iter().all(Option::is_none) {
        return;
    }
    let (Some(dim), Some(snapshot), Some(port)) = (
        world.dimension_id(),
        world.entity_snapshot(site),
        crate::transfer::load(world, site, true),
    ) else {
        return;
    };
    with_history(dim, site, |history| {
        history.reconcile(snapshot.incarnation, &port);
        for ((_, prior), update) in history.tasks.iter_mut().zip(changes) {
            if let Some(status) = update {
                *prior = status;
            }
        }
    });
    if !HAS_VIEWS.load(Ordering::Acquire) {
        return;
    }

    // An indicator is not a menu control. Keep the exact live filter/upgrade
    // slots and cursor, and never repaint a stale or differently configured view.
    let sessions = SESSIONS
        .lock()
        .ok()
        .map(|sessions| {
            sessions
                .iter()
                .filter(|(_, open)| {
                    open.role == Role::Exporter
                        && open.dimension == dim
                        && open.site == site
                        && open.incarnation == snapshot.incarnation
                        && open.shown.len() == MENU_SLOTS
                        && same_view(Role::Exporter, &open.snapshot, &snapshot.nbt)
                })
                .map(|(id, open)| (*id, open.clone()))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    for (id, mut open) in sessions {
        let prior = open.shown[9..18].to_vec();
        render(world, site, snapshot.incarnation, &port, &mut open.shown);
        let unchanged = prior
            .iter()
            .zip(&open.shown[9..18])
            .all(|(a, b)| match (a, b) {
                (None, None) => true,
                (Some(a), Some(b)) => {
                    a == b
                        || Stack::parse(a)
                            .zip(Stack::parse(b))
                            .is_some_and(|(a, b)| a.count == b.count && a.same_item(&b))
                }
                _ => false,
            });
        // Opening may race the machine tick or the audience may leave between
        // selection and publication. The next eligible tick repairs the view,
        // never reopens it and never sends a redundant status packet.
        if !unchanged {
            let _ = crate::grid_search::publish(api, world, id, open);
        }
    }
}
