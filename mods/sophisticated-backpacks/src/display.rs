//! Transient placed item displays, derived from the canonical bag and live cell.
use super::*;
use moddedmc_api::abi::ItemDisplay;

struct Visible {
    id: i32,
    stack: Vec<u8>,
}

type VisibleDisplays = HashMap<(usize, u64), Visible>;
static LIVE: LazyLock<Mutex<VisibleDisplays>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn pose(placement: &PlacedCarrier, settings: &settings::Display) -> ItemDisplay {
    let (dx, dz, yaw): (f64, f64, f32) = match placement.facing {
        HorizontalFacing::North => (0.0, -1.0, 0.0),
        HorizontalFacing::East => (1.0, 0.0, -90.0),
        HorizontalFacing::South => (0.0, 1.0, 180.0),
        HorizontalFacing::West => (-1.0, 0.0, 90.0),
    };
    // DisplayItemAnchor: an 8x8-pixel anchor centered at Y=9.6 pixels.
    // shortcut: use the face of the current barrel model until the native
    // backpack model can provide its recessed pouch anchor.
    let scale = 0.5;
    let distance = 0.5015 + f64::from(settings.depth) * scale / 15.95;
    let (sy, cy) = (yaw.to_radians() * 0.5).sin_cos();
    let (sz, cz) = (f32::from(settings.rotation).to_radians() * 0.5).sin_cos();
    let [x, y, z] = placement.position.map(f64::from);
    ItemDisplay {
        position: [x + 0.5 + dx * distance, y + 0.6, z + 0.5 + dz * distance],
        rotation: [sy * sz, sy * cz, cy * sz, cy * cz],
        scale: scale as f32,
        context: 8,
        interpolation: 0,
    }
}

pub(super) fn has_live() -> bool {
    LIVE.try_lock().is_ok_and(|live| !live.is_empty())
}

pub(super) fn tick(world: World<'_>) {
    let (Some(dimension), Ok(displays), Ok(mut live)) = (
        world.dimension_id(),
        moddedmc_api::stacks::require_displays(),
        LIVE.try_lock(),
    ) else {
        return;
    };
    let Some(store) = read(world) else { return };
    let mut seen = std::collections::BTreeSet::new();
    for (&id, placement) in &store.placed {
        if placement.dimension != dimension || !pump::live_endpoint(world, &store, id, placement) {
            continue;
        }
        let Some(bag) = store.bags.get(&store.canonical(id)) else {
            continue;
        };
        let settings = &bag.settings.display;
        let Some(stack) = settings
            .slot
            .and_then(|slot| bag.items.get(slot))
            .and_then(Option::as_deref)
            .and_then(filters::ghost)
        else {
            continue;
        };
        let key = (world.id(), id);
        seen.insert(key);
        let transform = pose(placement, settings);
        if let Some(visible) = live.get_mut(&key) {
            if displays.update(world, visible.id, &transform)
                && (visible.stack == stack || displays.set_item(world, visible.id, &stack))
            {
                visible.stack = stack;
                continue;
            }
            displays.remove(world, visible.id);
        }
        live.remove(&key);
        if let Some(display_id) = displays.spawn_item(world, &stack, &transform) {
            live.insert(
                key,
                Visible {
                    id: display_id,
                    stack,
                },
            );
        }
    }
    live.retain(|key, visible| {
        if key.0 != world.id() || seen.contains(key) {
            true
        } else {
            displays.remove(world, visible.id);
            false
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_tracks_facing_depth_and_rotation() {
        let mut placement = PlacedCarrier {
            dimension: "minecraft:overworld".into(),
            position: [10, 20, 30],
            facing: HorizontalFacing::North,
            waterlogged: false,
            stack: Vec::new(),
        };
        let mut settings = settings::Display::default();
        let north = pose(&placement, &settings);
        assert!(north.position[2] < 30.0);
        assert_eq!(north.rotation, [0.0, 0.0, 0.0, 1.0]);
        placement.facing = HorizontalFacing::East;
        let east = pose(&placement, &settings);
        assert!(east.position[0] > 11.0);
        settings.slot = Some(0);
        settings.rotate(true);
        settings.offset(1);
        let changed = pose(&placement, &settings);
        assert!(changed.position[0] > east.position[0]);
        assert_ne!(changed.rotation, east.rotation);
    }
}
