//! Item and fluid readouts on the configured face of an online Storage Monitor.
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
    Runtime, blocks, fluid_storage::BUCKET, network::Role, settings::Settings,
    storage_monitor::Monitor,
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
    config: Monitor,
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
        if let Some((face, config, amount)) = sample {
            let label_text = || format_amount(amount, config.fluid.is_some());
            if let Some(visual) = previous.as_mut().filter(|visual| {
                // Compare resource keys. NBT compounds have no stable serialization order.
                visual.face == face
                    && visual.config.fluid == config.fluid
                    && visual.config.filter.as_ref().map(|s| &s.key)
                        == config.filter.as_ref().map(|s| &s.key)
            }) && (visual.amount == amount
                || labels.set_text(world, visual.label, &label_text(), WHITE))
            {
                visual.amount = amount;
            } else {
                if let Some(visual) = previous.take() {
                    remove(visual);
                }
                if let Some((stack, pose)) = icon(&config, position, face)
                    && let Some(item) = items.spawn(world, &stack, &pose, 6)
                {
                    let layout = TextDisplay {
                        transform: transform(position, face, LABEL_HEIGHT, 0.52, [LABEL_SCALE; 3]),
                        billboard: 0,
                        alignment: 0,
                        opacity: u8::MAX,
                        flags: 0,
                        background: 0,
                        line_width: 128,
                    };
                    if let Some(label) = labels.spawn(world, &label_text(), WHITE, &layout) {
                        previous = Some(Visual {
                            face,
                            config,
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

fn read(api: Runtime, world: World<'_>, site: Pos) -> Option<(u8, Monitor, u64)> {
    let snapshot = world.entity_snapshot(site)?;
    let (block, face) = blocks::kind(api.content, snapshot.state)?;
    if block.role != Role::StorageMonitor {
        return None;
    }
    let config = Monitor::decode(&fastnbt::from_bytes(&snapshot.nbt).ok()?)?;
    let amount = config.amount(api, world, site)?;
    Some((face, config, amount))
}

fn icon(config: &Monitor, site: Pos, face: u8) -> Option<(Vec<u8>, BlockDisplay)> {
    const SCALE: [f32; 3] = [0.3, 0.3, 0.001];
    let Some(fluid) = &config.fluid else {
        return Some((
            config.filter.as_ref()?.with_count(1)?,
            transform(site, face, 0.0, 0.51, SCALE),
        ));
    };
    // FluidVariantFluidRenderer uses a fixed water tint, independent of the biome.
    let (sprite, color) = match fluid.id.as_str() {
        "minecraft:water" => ("minecraft:block/water_still".to_owned(), 0x3f76e4),
        "minecraft:lava" => ("minecraft:block/lava_still".to_owned(), 0xffffff),
        id => {
            let definition = moddedmc_api::fluid_world::require_native()
                .ok()?
                .definition(id)?;
            (
                definition.still_texture,
                definition.properties.tint_rgb as i32,
            )
        }
    };
    let carrier = fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "minecraft:paper", "count": 1i32,
        "components": {"minecraft:custom_data": {"moddedmc:fluid_box": {
            "height": 1.0f32, "depth": 0.5f32,
            "segments": [{"sprite": sprite, "color": color, "x0": -0.5f32, "x1": 0.5f32}]
        }}}
    }))
    .ok()?;
    // The fluid volume starts at y=0. Center its 0.3-block face at z=0.51.
    Some((carrier, transform(site, face, -0.15, 0.5095, SCALE)))
}

fn format_amount(amount: u64, fluid: bool) -> String {
    let digits = (if fluid { amount / BUCKET } else { amount }).to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, digit) in digits.bytes().enumerate() {
        if i != 0 && (digits.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(char::from(digit));
    }
    if fluid {
        let remainder = amount % BUCKET;
        if remainder != 0 {
            grouped.push_str(format!(".{remainder:03}").trim_end_matches('0'));
        }
        grouped.push('B');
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
