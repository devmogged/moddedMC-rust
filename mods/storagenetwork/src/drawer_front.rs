//! The Drawer has no stock of its own. Show its saved ghost and the amount currently
//! visible through its live network, without writing these transient displays to NBT.

use crate::{Runtime, blocks, filter, graph, inventory, live, stack::Stack, topology::neighbor};
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    abi::{BlockDisplay, ItemDisplay, TextDisplay, TextDisplayHandle},
    content::{self, ContentEvent, World},
    stacks,
};
use std::{
    collections::{HashMap, HashSet},
    f32::consts::FRAC_1_SQRT_2,
    sync::{
        LazyLock, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

const ID: &str = "storagenetwork:drawer";
const DEFAULT_POLL_TICKS: i64 = 10;
static POLL_TICKS: OnceLock<i64> = OnceLock::new();

fn poll_ticks(config: &toml::Table) -> Option<i64> {
    let Some(general) = config.get("storagenetwork") else {
        return Some(DEFAULT_POLL_TICKS);
    };
    match general.as_table()?.get("drawerPollInterval") {
        None => Some(DEFAULT_POLL_TICKS),
        Some(value) => value
            .as_integer()
            .filter(|value| (1..=4096).contains(value)),
    }
}

fn load_poll_ticks() -> i64 {
    let path = moddedmc_api::data_dir().join("server.toml");
    let config = match std::fs::read_to_string(&path) {
        Ok(text) => toml::from_str::<toml::Table>(&text).ok(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return DEFAULT_POLL_TICKS,
        Err(_) => None,
    };
    config.as_ref().and_then(poll_ticks).unwrap_or_else(|| {
        moddedmc_api::warn(
            "storagenetwork: invalid storagenetwork.drawerPollInterval in server.toml; using 10 ticks",
        );
        DEFAULT_POLL_TICKS
    })
}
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
    stacks::require_displays()?;
    stacks::require_text_displays()?;
    POLL_TICKS.get_or_init(load_poll_ticks);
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
    let interval = *POLL_TICKS.get().unwrap_or(&DEFAULT_POLL_TICKS);
    let poll = world
        .game_time()
        .unwrap_or((tick % interval as u64) as i64)
        .rem_euclid(interval)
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
    let (Ok(displays), Ok(labels)) = (stacks::require_displays(), stacks::require_text_displays())
    else {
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
        if let Some((face, ghost, crosses_chunk)) = read(api, world, site) {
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
            let (icon, layout) = face_poses(site, face);
            if let Some(visual) = previous
                .as_mut()
                .filter(|visual| visual.face == face && visual.ghost.same_item(&ghost))
                // The front may be in an independently unloaded chunk. Verify that
                // both transient entities still exist when the Drawer itself stayed loaded.
                && (!crosses_chunk || displays.update(world, visual.item, &icon))
                && ((visual.count == count && !crosses_chunk)
                    || labels.set_text(world, visual.label, &format_count(count), WHITE))
            {
                visual.count = count;
            } else {
                if let Some(visual) = previous.take() {
                    remove(visual);
                }
                if let Some(item) = displays.spawn_item(world, &ghost.raw, &icon) {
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

fn read(api: Runtime, world: World<'_>, site: Pos) -> Option<(u8, Stack, bool)> {
    let (policy, snap) = filter::load_snapshot(world, site, ID)?;
    let (block, face) = blocks::kind(api.content, snap.state)?;
    if block.id != ID {
        return None;
    }
    // Older saves could record a vertical hit face. Keep that state readable
    // without rewriting the save; use the released block's default north front.
    let face = if matches!(face, 2..=5) { face } else { 2 };
    let ghost = policy.patterns.into_iter().next()?;
    let front = neighbor(site, face)?;
    let crosses_chunk = (site.x >> 4, site.z >> 4) != (front.x >> 4, front.z >> 4);
    if crosses_chunk {
        let mut state = [content::UNLOADED_STATE];
        if !world.read(&[front], &mut state) || state[0] == content::UNLOADED_STATE {
            return None;
        }
    }
    Some((face, ghost, crosses_chunk))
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

fn face_poses(site: Pos, face: u8) -> (ItemDisplay, TextDisplay) {
    let (x, z, y, w) = match face {
        2 => (0., -1., 1., 0.),
        4 => (-1., 0., -FRAC_1_SQRT_2, FRAC_1_SQRT_2),
        5 => (1., 0., FRAC_1_SQRT_2, FRAC_1_SQRT_2),
        _ => (0., 1., 0., 1.),
    };
    // Place the real anchor in the front cell so vanilla samples exactly that
    // cell's sky and block light, rather than the darkness inside the Drawer.
    let position = [
        f64::from(site.x) + 0.5 + f64::from(x) * 0.51,
        f64::from(site.y) + 0.5,
        f64::from(site.z) + 0.5 + f64::from(z) * 0.51,
    ];
    let rotation = [0., y, 0., w];
    let item = ItemDisplay {
        position,
        rotation,
        scale: 0.5,
        context: FIXED,
        interpolation: 0,
    };
    const PIXEL: f32 = 0.015625;
    let label = TextDisplay {
        transform: BlockDisplay {
            position,
            // Vanilla TextDisplay pre-translates by one pixel horizontally and
            // minus one line (10 pixels) vertically; cancel those shifts to
            // reproduce DrawerRenderer's centered text at -0.3, 0.001.
            translation: [
                x * 0.001 - z * PIXEL,
                -0.3 - 10. * PIXEL,
                z * 0.001 + x * PIXEL,
            ],
            rotation,
            scale: [PIXEL / 0.025; 3],
            transform_interpolation: 0,
            position_interpolation: 0,
            brightness: -1,
        },
        billboard: 0,
        alignment: 0,
        opacity: u8::MAX,
        flags: 0,
        background: 0,
        line_width: 128,
    };
    (item, label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawer_poll_configuration_obeys_release_limits() {
        for (source, expected) in [
            ("", Some(10)),
            ("[storagenetwork]", Some(10)),
            ("storagenetwork = false", None),
            ("[storagenetwork]\ndrawerPollInterval = 1", Some(1)),
            ("[storagenetwork]\ndrawerPollInterval = 64", Some(64)),
            ("[storagenetwork]\ndrawerPollInterval = 4096", Some(4096)),
            ("[storagenetwork]\ndrawerPollInterval = 4097", None),
            ("[storagenetwork]\ndrawerPollInterval = 0", None),
            ("[storagenetwork]\ndrawerPollInterval = -1", None),
            ("[storagenetwork]\ndrawerPollInterval = '10'", None),
        ] {
            let config = toml::from_str::<toml::Table>(source).unwrap();
            assert_eq!(poll_ticks(&config), expected, "{source}");
        }
    }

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
