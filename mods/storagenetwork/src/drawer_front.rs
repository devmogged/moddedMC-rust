//! The Drawer has no stock of its own. Show its saved ghost and the amount currently
//! visible through its live network, without writing these transient displays to NBT.

use crate::{Runtime, blocks, filter, graph, inventory, live, stack::Stack};
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    abi::{BlockDisplay, TextDisplay, TextDisplayHandle},
    content::{self, ContentEvent, World},
    stacks,
};
use std::{
    collections::{HashMap, HashSet},
    f32::consts::FRAC_1_SQRT_2,
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

const ID: &str = "storagenetwork:drawer";
const POLL_TICKS: i64 = 10; // ConfigRegistry.drawerPollInterval default in 1.13.2.
const WHITE: u32 = 0xffffff;
const FIXED: u8 = 8;

#[derive(Default)]
struct Sites {
    visual: HashMap<Pos, Option<Visual>>,
    changed: HashSet<Pos>,
}

struct Visual {
    face: u8,
    ghost: Stack,
    count: i32,
    item: i32,
    label: TextDisplayHandle,
}

static SITES: LazyLock<Mutex<HashMap<usize, Sites>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static HAS_CHANGES: AtomicBool = AtomicBool::new(false);

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    stacks::require_item_transforms()?;
    stacks::require_text_displays()?;
    Ok(())
}

pub(super) fn mark(world: World<'_>, site: Pos) {
    if let Ok(mut index) = SITES.lock()
        && let Some(sites) = index.get_mut(&world.id())
        && sites.visual.contains_key(&site)
    {
        sites.changed.insert(site);
        HAS_CHANGES.store(true, Ordering::Release);
    }
}

pub(super) fn tick(api: Runtime, world: World<'_>, tick: u64, events: &[ContentEvent]) {
    let world_id = world.id();
    let poll = world
        .game_time()
        .unwrap_or((tick % POLL_TICKS as u64) as i64)
        .rem_euclid(POLL_TICKS)
        == 0;
    if !poll && events.is_empty() && !HAS_CHANGES.load(Ordering::Acquire) {
        return;
    }
    let (due, removed) = {
        let Ok(mut index) = SITES.lock() else { return };
        let sites = index.entry(world_id).or_default();
        let mut removed = Vec::new();
        for event in events {
            let present = event.reason != content::UNLOADED
                && blocks::kind(api.content, event.state).is_some_and(|(block, _)| block.id == ID);
            if present {
                sites.visual.entry(event.position).or_default();
                if event.reason != content::NEIGHBOR_CHANGED {
                    sites.changed.insert(event.position);
                }
            } else if let Some(previous) = sites.visual.remove(&event.position) {
                sites.changed.remove(&event.position);
                removed.extend(previous);
            }
        }
        let due: Vec<_> = if poll {
            sites.changed.clear();
            sites
                .visual
                .iter_mut()
                .map(|(&pos, visual)| (pos, visual.take()))
                .collect()
        } else {
            sites
                .changed
                .drain()
                .filter_map(|pos| Some((pos, sites.visual.get_mut(&pos)?.take())))
                .collect()
        };
        if sites.visual.is_empty() {
            index.remove(&world_id);
        }
        HAS_CHANGES.store(
            index.values().any(|sites| !sites.changed.is_empty()),
            Ordering::Release,
        );
        (due, removed)
    };
    if due.is_empty() && removed.is_empty() {
        return;
    }
    let (Ok(displays), Ok(items), Ok(labels)) = (
        stacks::require_displays(),
        stacks::require_item_transforms(),
        stacks::require_text_displays(),
    ) else {
        return;
    };
    let remove = |visual: Visual| {
        displays.remove(world, visual.item);
        labels.remove(world, visual.label);
    };
    for visual in removed {
        remove(visual);
    }
    let positions = due.iter().map(|(pos, _)| *pos).collect::<HashSet<_>>();
    let mut components = HashMap::new();
    let mut roots = HashMap::new();
    let mut counts = Vec::<HashMap<String, i32>>::new();
    for (site, mut previous) in due {
        if let Some((face, ghost)) = read(api, world, site) {
            let index = components.get(&site).copied().or_else(|| {
                let net = graph(api, world, site).ok()?;
                // A refresh uses one live count snapshot per root even when several
                // Drawers ask for different items or point in different directions.
                let index = *roots.entry(net.root.clone()).or_insert_with(|| {
                    let index = counts.len();
                    let mut by_item = HashMap::<String, i32>::new();
                    for entry in inventory::linked_list(&live(api, world), &net).unwrap_or_default()
                    {
                        let count = by_item.entry(entry.item.id).or_default();
                        *count = count.wrapping_add(entry.available as i32);
                    }
                    counts.push(by_item);
                    index
                });
                for &pos in net
                    .local
                    .nodes
                    .keys()
                    .filter(|pos| positions.contains(*pos))
                {
                    components.insert(pos, index);
                }
                Some(index)
            });
            let count = index
                .and_then(|index| counts[index].get(&ghost.id).copied())
                .unwrap_or_default();
            if let Some(visual) = previous
                .as_mut()
                .filter(|visual| visual.face == face && visual.ghost.same_item(&ghost))
                && (visual.count == count
                    || labels.set_text(world, visual.label, &format_count(count), WHITE))
            {
                visual.count = count;
            } else {
                if let Some(visual) = previous.take() {
                    remove(visual);
                }
                if let Some(item) =
                    items.spawn(world, &ghost.raw, &transform(site, face, false), FIXED)
                {
                    let layout = TextDisplay {
                        transform: transform(site, face, true),
                        billboard: 0,
                        alignment: 0,
                        opacity: u8::MAX,
                        flags: 0,
                        background: 0,
                        line_width: 128,
                    };
                    if let Some(label) = labels.spawn(world, &format_count(count), WHITE, &layout) {
                        previous = Some(Visual {
                            face,
                            ghost,
                            count,
                            item,
                            label,
                        });
                    } else {
                        displays.remove(world, item);
                    }
                }
            }
        } else if let Some(visual) = previous.take() {
            remove(visual);
        }
        if let Some(visual) = previous {
            if let Ok(mut index) = SITES.lock()
                && let Some(view) = index
                    .get_mut(&world_id)
                    .and_then(|sites| sites.visual.get_mut(&site))
            {
                *view = Some(visual);
            } else {
                remove(visual);
            }
        }
    }
}

fn read(api: Runtime, world: World<'_>, site: Pos) -> Option<(u8, Stack)> {
    let (policy, snap) = filter::load_snapshot(world, site, ID)?;
    let (block, face) = blocks::kind(api.content, snap.state)?;
    if block.id != ID || !matches!(face, 2..=5) {
        return None;
    }
    Some((face, policy.patterns.into_iter().next()?))
}

fn format_count(count: i32) -> String {
    let (divisor, suffix) = match count {
        ..=999 => return count.to_string(),
        1_000..=999_999 => (1_000., 'K'),
        1_000_000..=999_999_999 => (1_000_000., 'M'),
        _ => (1_000_000_000., 'B'),
    };
    format!("{}{suffix}", (count as f32 / divisor).round() as i32)
}

fn transform(site: Pos, face: u8, label: bool) -> BlockDisplay {
    let (x, z, y, w) = match face {
        2 => (0., -1., 1., 0.),
        4 => (-1., 0., -FRAC_1_SQRT_2, FRAC_1_SQRT_2),
        5 => (1., 0., FRAC_1_SQRT_2, FRAC_1_SQRT_2),
        _ => (0., 1., 0., 1.),
    };
    let (height, depth, scale) = if label {
        // The stock TextDisplay adds a 0.025 world units/pixel render transform.
        (-0.3, 0.511, 0.015625 / 0.025)
    } else {
        (0., 0.51, 0.5)
    };
    BlockDisplay {
        // Anchor to the Drawer chunk, even if the visible front crosses its edge.
        position: [
            f64::from(site.x) + 0.5,
            f64::from(site.y) + 0.5,
            f64::from(site.z) + 0.5,
        ],
        translation: [x * depth, height, z * depth],
        rotation: [0., y, 0., w],
        scale: [scale; 3],
        transform_interpolation: 0,
        position_interpolation: 0,
        brightness: -1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_count_uses_the_original_thresholds_and_rounds_whole_units() {
        for (count, expected) in [
            (0, "0"),
            (999, "999"),
            (1000, "1K"),
            (1499, "1K"),
            (1500, "2K"),
            (999999, "1000K"),
            (1250000, "1M"),
            (1850000000, "2B"),
        ] {
            assert_eq!(format_count(count), expected);
        }
    }
}
