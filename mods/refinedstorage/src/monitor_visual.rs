//! Item readout on the configured face of an online Storage Monitor.
use std::{
    collections::HashMap,
    f64::consts::FRAC_PI_2,
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use moddedmc_api::{
    Pos,
    abi::{BlockDisplay, TextDisplay, TextDisplayHandle},
    content::{self, ContentEvent, World},
    stacks,
};

use crate::{
    Runtime, blocks, graph, network::Role, network_amount, settings::Settings, storage_monitor,
};

const REFRESH_TICKS: u64 = 10;
const MAX_REFRESH_PER_TICK: usize = 32;
const FULL_BRIGHT: i32 = (15 << 4) | (15 << 20);
const WHITE: u32 = 0xffffff;
const LABEL_PIXEL_SCALE: f32 = 1.0 / 124.0;
const LABEL_SCALE: f32 = LABEL_PIXEL_SCALE / 0.025;
const LABEL_HEIGHT: f64 = -0.23 - 9.0 / 124.0;

#[derive(Default)]
struct Site {
    next: u64,
    shown: Option<Visual>,
}

struct Visual {
    face: u8,
    stack: Vec<u8>,
    amount: u64,
    item: i32,
    label: TextDisplayHandle,
}

static SITES: LazyLock<Mutex<HashMap<usize, HashMap<Pos, Site>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static HAS_SITES: AtomicBool = AtomicBool::new(false);

pub(crate) fn tick(api: Runtime, world: World<'_>, now: u64, events: &[ContentEvent]) {
    if events.is_empty() && !HAS_SITES.load(Ordering::Acquire) {
        return;
    }
    let (removed, due) = {
        let Ok(mut index) = SITES.lock() else { return };
        if events.is_empty() && !index.contains_key(&world.id()) {
            return;
        }
        let sites = index.entry(world.id()).or_default();
        let mut removed = Vec::new();
        for event in events {
            let present = event.reason != content::UNLOADED
                && blocks::kind(api.content, event.state)
                    .is_some_and(|(block, _)| block.role == Role::StorageMonitor);
            if present {
                sites.entry(event.position).or_default().next = now;
            } else if let Some(visual) = sites.remove(&event.position).and_then(|site| site.shown) {
                removed.push(visual);
            }
        }
        let mut due = sites
            .iter()
            .filter(|(_, site)| site.next <= now)
            .map(|(&position, site)| (site.next, position))
            .collect::<Vec<_>>();
        due.sort_unstable_by_key(|(time, _)| *time);
        due.truncate(MAX_REFRESH_PER_TICK);
        if sites.is_empty() {
            index.remove(&world.id());
        }
        HAS_SITES.store(!index.is_empty(), Ordering::Release);
        (removed, due)
    };
    if removed.is_empty() && due.is_empty() {
        return;
    }
    let (Ok(displays), Ok(labels), Ok(items)) = (
        stacks::require_displays(),
        stacks::require_text_displays(),
        stacks::require_item_transforms(),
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
    for (_, position) in due {
        let Some(previous) = SITES.lock().ok().and_then(|mut index| {
            let site = index.get_mut(&world.id())?.get_mut(&position)?;
            site.next = now.saturating_add(REFRESH_TICKS);
            Some(site.shown.take())
        }) else {
            continue;
        };
        let sample = read(api, world, position);
        let mut previous = previous;
        if let Some((face, stack, amount)) = sample {
            if let Some(visual) = previous
                .as_mut()
                .filter(|visual| visual.face == face && visual.stack == stack)
                && (visual.amount == amount
                    || labels.set_text(world, visual.label, &format_amount(amount), WHITE))
            {
                visual.amount = amount;
            } else {
                if let Some(visual) = previous.take() {
                    remove(visual);
                }
                if let Some(item) = items.spawn(
                    world,
                    &stack,
                    &transform(position, face, 0.0, 0.51, [0.3, 0.3, 0.001]),
                    6,
                ) {
                    let layout = TextDisplay {
                        transform: transform(position, face, LABEL_HEIGHT, 0.52, [LABEL_SCALE; 3]),
                        billboard: 0,
                        alignment: 0,
                        opacity: u8::MAX,
                        flags: 0,
                        background: 0,
                        line_width: 128,
                    };
                    if let Some(label) = labels.spawn(world, &format_amount(amount), WHITE, &layout)
                    {
                        previous = Some(Visual {
                            face,
                            stack,
                            amount,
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
                && let Some(site) = index
                    .get_mut(&world.id())
                    .and_then(|sites| sites.get_mut(&position))
            {
                site.shown = Some(visual);
            } else {
                remove(visual);
            }
        }
    }
}

fn read(api: Runtime, world: World<'_>, site: Pos) -> Option<(u8, Vec<u8>, u64)> {
    let snapshot = world.entity_snapshot(site)?;
    let (block, face) = blocks::kind(api.content, snapshot.state)?;
    let config = storage_monitor::Monitor::decode(&fastnbt::from_bytes(&snapshot.nbt).ok()?)?;
    if block.role != Role::StorageMonitor || !config.enabled(world, site) {
        return None;
    }
    let filter = config.filter.as_ref()?;
    let network = graph(api, world, site).ok()?;
    let amount = network_amount(api, world, &network, filter, config.fuzzy)?;
    Some((face, filter.with_count(1)?, amount))
}

fn format_amount(amount: u64) -> String {
    let digits = amount.to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, digit) in digits.bytes().enumerate() {
        if i != 0 && (digits.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(char::from(digit));
    }
    grouped
}

fn transform(site: Pos, face: u8, top: f64, depth: f64, scale: [f32; 3]) -> BlockDisplay {
    let (yaw, pitch) = match face {
        0 => (0.0, FRAC_PI_2),
        1 => (0.0, -FRAC_PI_2),
        2 => (2.0 * FRAC_PI_2, 0.0),
        4 => (-FRAC_PI_2, 0.0),
        5 => (FRAC_PI_2, 0.0),
        _ => (0.0, 0.0),
    };
    let (sy, cy) = yaw.sin_cos();
    let (sx, cx) = pitch.sin_cos();
    let toward = top * sx + depth * cx;
    // Keep the transient anchored in the monitor's chunk at chunk boundaries.
    let position = [
        f64::from(site.x) + 0.5,
        f64::from(site.y) + 0.5,
        f64::from(site.z) + 0.5,
    ];
    let translation = [toward * sy, top * cx - depth * sx, toward * cy].map(|value| value as f32);
    let (sy, cy) = (yaw / 2.0).sin_cos();
    let (sx, cx) = (pitch / 2.0).sin_cos();
    BlockDisplay {
        position,
        translation,
        rotation: [cy * sx, sy * cx, -sy * sx, cy * cx].map(|v| v as f32),
        scale,
        transform_interpolation: 0,
        position_interpolation: 0,
        brightness: FULL_BRIGHT,
    }
}
