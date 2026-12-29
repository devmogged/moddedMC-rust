//! Railways Paint Pitcher ammunition for Create's Potato Cannon.

use std::{
    collections::{HashMap, HashSet},
    panic::catch_unwind,
};

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry, abi,
    content::{self, Content, World},
    services::{self, create_potato_cannon},
    tags,
};

use super::painting::{self, Stack};

const LEVELS_PER_SHOT: i32 = 8;
const SPLASH_RADIUS: f32 = 5.0;
// 1.7.4 reduces the sampled cube shell from radius 16 to radius 8 while
// retaining the actual five-block trace distance and unique hit positions.
const SPLASH_GRID_RADIUS: i32 = 8;
const FACE_OFFSETS: [[i32; 3]; 6] = [
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
    [-1, 0, 0],
    [1, 0, 0],
];

static ACTION: create_potato_cannon::Table = create_potato_cannon::Table {
    size: size_of::<create_potato_cannon::Table>(),
    prepare,
    hit,
};

pub(super) fn publish(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let services = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: ACTION uses the stable v1 layout and remains live for the process.
    unsafe {
        services.publish(
            registry,
            "railways:potato_cannon_action/paint",
            create_potato_cannon::VERSION,
            (&raw const ACTION).cast(),
        )
    }
}

fn color(stack: &Stack) -> Option<&'static str> {
    let name = painting::item(stack)?
        .strip_prefix("railways:")?
        .strip_suffix("_paint_pitcher")?;
    if name == "sandy" {
        return Some("netherite");
    }
    super::palettes::COLORS
        .iter()
        .find(|&&(color, _, _)| color == name && color != "netherite")
        .map(|&(color, _, _)| color)
}

unsafe extern "C" fn prepare(original: abi::Str, sink: abi::Sink) -> bool {
    catch_unwind(|| {
        if original.ptr.is_null() || !(1..=abi::MAX_STACK_BYTES).contains(&original.len) {
            return false;
        }
        // SAFETY: the caller supplies the bounded original stack for this call.
        let original = unsafe { original.bytes() };
        let Ok(mut pitcher) = fastnbt::from_bytes::<Stack>(original) else {
            return false;
        };
        let Some(levels) = painting::levels(&pitcher).filter(|_| color(&pitcher).is_some()) else {
            return false;
        };
        let used = levels.min(LEVELS_PER_SHOT);
        let mut projectile = pitcher.clone();
        projectile.insert("count".into(), Value::Int(1));
        if painting::set_levels(&mut projectile, used).is_none() {
            return false;
        }
        let replacement = if painting::unbreakable(&pitcher) {
            original.to_vec()
        } else {
            if painting::set_levels(&mut pitcher, levels - used).is_none() {
                return false;
            }
            let Ok(bytes) = fastnbt::to_bytes(&pitcher) else {
                return false;
            };
            bytes
        };
        let Ok(shot) = fastnbt::to_bytes(&projectile) else {
            return false;
        };
        // SAFETY: the live sink immediately copies both complete stacks.
        unsafe {
            (sink.put)(sink.ctx, 0, abi::Str::new(&replacement));
            (sink.put)(sink.ctx, 1, abi::Str::new(&shot));
        }
        true
    })
    .unwrap_or(false)
}

unsafe extern "C" fn hit(world: abi::WorldRef, position: Pos, face: u8, stack: abi::Str) -> bool {
    catch_unwind(|| {
        if stack.ptr.is_null() || !(1..=abi::MAX_STACK_BYTES).contains(&stack.len) {
            return false;
        }
        // SAFETY: the caller lends the complete projectile stack for this impact.
        let Ok(pitcher) = fastnbt::from_bytes::<Stack>(unsafe { stack.bytes() }) else {
            return false;
        };
        let Some(color) = color(&pitcher) else {
            return false;
        };
        if let (Some(levels), Some(&normal), Ok(content)) = (
            painting::levels(&pitcher),
            FACE_OFFSETS.get(usize::from(face)),
            content::require(),
        ) {
            // SAFETY: the projectile's world stays live for this synchronous call.
            unsafe {
                services::with_borrowed_world(world, |world| {
                    splash(world, content, position, normal, color, levels)
                })
            };
        }
        true
    })
    .unwrap_or(false)
}

fn splash(
    world: World<'_>,
    content: Content,
    hit: Pos,
    normal: [i32; 3],
    color: &str,
    mut levels: i32,
) {
    let source = offset(hit, normal);
    let before = painting::projectile_color(world, content, hit).filter(|&before| before != color);
    if before.is_some() && painting::projectile_repaint(world, content, hit, color) {
        levels -= 1;
        if levels == 0 {
            return;
        }
    }

    let mut blocking = HashMap::new();
    let tags = tags::require().ok();
    let mut is_blocking = |position| {
        *blocking.entry(position).or_insert_with(|| {
            let mut state = [content::UNLOADED_STATE];
            if !world.read(&[position], &mut state) || state[0] == content::UNLOADED_STATE {
                return true;
            }
            content.describe_state(state[0]).is_none_or(|selector| {
                let id = selector.split('[').next().unwrap_or(&selector);
                !matches!(
                    id,
                    "minecraft:air"
                        | "minecraft:cave_air"
                        | "minecraft:void_air"
                        | "minecraft:water"
                        | "minecraft:lava"
                ) && !tags.is_some_and(|tags| tags.contains("block", "minecraft:replaceable", id))
            })
        })
    };
    let mut targets = splash_targets(source, hit, &mut is_blocking)
        .into_iter()
        .filter(|&target| {
            painting::projectile_color(world, content, target)
                .is_some_and(|found| found != color && before.is_none_or(|before| before == found))
        })
        .collect::<Vec<_>>();
    targets.sort_by_key(|pos| {
        let delta = [pos.x - hit.x, pos.y - hit.y, pos.z - hit.z];
        (
            delta.into_iter().map(|n| n * n).sum::<i32>(),
            pos.x,
            pos.y,
            pos.z,
        )
    });
    for target in targets {
        if painting::projectile_repaint(world, content, target, color) {
            levels -= 1;
            if levels == 0 {
                break;
            }
        }
    }
}

fn visit_splash_directions(mut visit: impl FnMut([i32; 3])) {
    let r = SPLASH_GRID_RADIUS;
    for x in -r..=r {
        for y in -r..=r {
            for z in -r..=r {
                if x.abs().max(y.abs()).max(z.abs()) == r {
                    visit([x, y, z]);
                }
            }
        }
    }
}

fn splash_targets(source: Pos, hit: Pos, blocking: &mut impl FnMut(Pos) -> bool) -> HashSet<Pos> {
    let mut targets = HashSet::new();
    visit_splash_directions(|direction| {
        if let Some(target) = trace(source, direction, blocking)
            && target != hit
        {
            targets.insert(target);
        }
    });
    targets
}

fn trace(source: Pos, direction: [i32; 3], blocking: &mut impl FnMut(Pos) -> bool) -> Option<Pos> {
    // Released PaintPitcherItem builds a float-normalized five-block endpoint,
    // then traverses the finite segment from the source cell's center.
    let length = (direction.into_iter().map(|n| n * n).sum::<i32>() as f32).sqrt();
    if length == 0.0 {
        return None;
    }
    let mut position = [source.x, source.y, source.z];
    let from = position.map(|coordinate| f64::from(coordinate) + 0.5);
    let to: [f64; 3] =
        std::array::from_fn(|i| from[i] + f64::from(SPLASH_RADIUS * direction[i] as f32 / length));

    // Match the pinned host's block traversal convention: adjust both ends
    // slightly outwards before comparing crossings on the finite segment.
    // The start is at the cell center and cannot cross its boundary here.
    let adjust = -1.0e-7;
    let start: [f64; 3] = std::array::from_fn(|i| from[i] + (to[i] - from[i]) * adjust);
    let end: [f64; 3] = std::array::from_fn(|i| to[i] + (from[i] - to[i]) * adjust);
    let step = direction.map(i32::signum);
    let stride: [f64; 3] = std::array::from_fn(|i| {
        if step[i] == 0 {
            f64::MAX
        } else {
            f64::from(step[i]) / (end[i] - start[i])
        }
    });
    let mut crossing: [f64; 3] = std::array::from_fn(|i| {
        let fraction = start[i] - f64::from(position[i]);
        stride[i]
            * if step[i] > 0 {
                1.0 - fraction
            } else {
                fraction
            }
    });
    loop {
        let [x, y, z] = position;
        let here = Pos { x, y, z };
        if blocking(here) {
            return Some(here);
        }
        let [x, y, z] = crossing;
        let axis = if x < y && x < z {
            0
        } else if y < z {
            1
        } else {
            2
        };
        if crossing[axis] > 1.0 {
            return None;
        }
        crossing[axis] += stride[axis];
        position[axis] += step[axis];
    }
}

fn offset(position: Pos, [x, y, z]: [i32; 3]) -> Pos {
    position.offset(x, y, z)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_174_samples_the_exact_smaller_cube_surface() {
        let mut directions = HashSet::new();
        visit_splash_directions(|direction| {
            assert_eq!(direction.into_iter().map(i32::abs).max(), Some(8));
            assert!(directions.insert(direction));
        });
        // A cube shell of integral radius r contains 24*r*r + 2 samples.
        // The previous radius 16 used 6146, not a longer actual splash.
        assert_eq!(directions.len(), 1538);
        assert!(directions.contains(&[8, 0, 0]));
        assert!(directions.contains(&[0, -8, 0]));
        assert!(directions.contains(&[-8, 8, -8]));
    }

    #[test]
    fn native_trace_retains_its_distance_and_first_obstruction() {
        let start = Pos { x: 0, y: 0, z: 0 };
        let near = Pos { x: 1, y: 0, z: 0 };
        let far = Pos { x: 3, y: 0, z: 0 };
        let limit = Pos { x: 5, y: 0, z: 0 };
        let beyond = Pos { x: 6, y: 0, z: 0 };
        assert_eq!(
            trace(start, [8, 0, 0], &mut |cell| cell == near || cell == far),
            Some(near)
        );
        assert_eq!(
            trace(start, [8, 0, 0], &mut |cell| cell == limit),
            Some(limit)
        );
        assert_eq!(trace(start, [8, 0, 0], &mut |cell| cell == beyond), None);
        assert_eq!(trace(start, [0, 0, 0], &mut |_| true), None);
    }

    #[test]
    fn finite_segment_crossings_preserve_released_paint_endpoint_membership() {
        // Both released direction vectors cross corner boundaries in the
        // same synthetic wall; float endpoint construction followed by the
        // host's adjusted segment traversal chooses a different first cell
        // than the previous double-precision distance-stride approximation.
        let source = Pos {
            x: 7,
            y: 150,
            z: 13,
        };
        let direct = Pos {
            x: 7,
            y: 150,
            z: 12,
        };
        let mut wall =
            |cell: Pos| cell.z == 12 && (7..=9).contains(&cell.x) && (150..=152).contains(&cell.y);
        let upper = Pos {
            x: 8,
            y: 152,
            z: 12,
        };
        let right = Pos {
            x: 9,
            y: 151,
            z: 12,
        };
        assert_eq!(trace(source, [2, 8, -2], &mut wall), Some(upper));
        assert_eq!(trace(source, [8, 2, -2], &mut wall), Some(right));
        let earlier = Pos {
            x: 7,
            y: 151,
            z: 13,
        };
        assert_eq!(
            trace(source, [2, 8, -2], &mut |cell| wall(cell)
                || cell == earlier),
            Some(earlier)
        );
        let intervening = Pos {
            x: 8,
            y: 151,
            z: 13,
        };
        let targets = splash_targets(source, direct, &mut |cell| {
            wall(cell) || cell == intervening
        });
        assert!(targets.contains(&upper));
        assert!(targets.contains(&right));
        assert!(!targets.contains(&direct));
    }

    #[test]
    fn native_splash_targets_stay_unique_and_exclude_the_direct_hit() {
        let source = Pos { x: 0, y: 0, z: 0 };
        let direct = Pos { x: 1, y: 0, z: 0 };
        let neighbor = Pos { x: -1, y: 0, z: 0 };
        let mut visits = 0;
        let targets = splash_targets(source, direct, &mut |cell| {
            if cell == neighbor {
                visits += 1;
            }
            cell == direct || cell == neighbor
        });
        assert!(visits > 1);
        assert_eq!(targets, HashSet::from([neighbor]));
    }
}
