//! Half-block routing from Create 6.0.10 FactoryPanelConnection.getPath.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Direction {
    South,
    North,
    West,
    East,
}

impl Direction {
    pub(super) fn step(self) -> [i32; 2] {
        match self {
            Self::South => [0, 1],
            Self::North => [0, -1],
            Self::West => [-1, 0],
            Self::East => [1, 0],
        }
    }

    pub(super) fn opposite(self) -> Self {
        match self {
            Self::South => Self::North,
            Self::North => Self::South,
            Self::West => Self::East,
            Self::East => Self::West,
        }
    }
}

fn add(a: [i32; 2], b: [i32; 2]) -> [i32; 2] {
    [a[0] + b[0], a[1] + b[1]]
}

fn distance(a: [i32; 2], direction: Direction) -> i32 {
    let b = add(a, direction.step());
    b[0].abs() + b[1].abs()
}

fn candidate(diff: [i32; 2], mode: i32) -> Vec<Direction> {
    use Direction::{East, North, South, West};
    let mut first = [0, 0];
    let mut last = diff;
    if mode > 1 {
        let flip_x = (diff[0] > 0) ^ (mode % 2 == 1);
        let flip_z = (diff[1] > 0) ^ (mode % 2 == 0);
        let floor = diff.map(|v| v.div_euclid(2));
        let ceil = diff.map(|v| -(-v).div_euclid(2));
        first = [
            if flip_x { floor[0] } else { ceil[0] },
            if flip_z { floor[1] } else { ceil[1] },
        ];
        last = [diff[0] - first[0], diff[1] - first[1]];
    }
    let mut current: Option<Direction> = None;
    let mut path = Vec::new();
    for mut remaining in [first, last] {
        let z_preferred = if mode == 4 {
            remaining[1].abs() > remaining[0].abs()
        } else {
            mode % 2 == 1
        };
        let order = if z_preferred {
            [South, North, West, East]
        } else {
            [West, East, South, North]
        };
        for _ in 0..100 {
            if remaining == [0, 0] {
                break;
            }
            // The release preserves the preceding direction on equal distance,
            // and excludes its opposite while choosing the next step.
            let previous = current;
            for d in order {
                if previous.is_some_and(|p| p.opposite() == d) {
                    continue;
                }
                if current.is_none_or(|c| distance(remaining, d) < distance(remaining, c)) {
                    current = Some(d);
                }
            }
            let Some(d) = current else { break };
            remaining = add(remaining, d.step());
            path.push(d);
        }
    }
    path
}

/// `diff` is the destination minus source in the receiving gauge's local
/// half-block grid; the returned steps travel from receiver to source.
pub(super) fn route(
    diff: [i32; 2],
    mode: i32,
    mut blocked: impl FnMut([i32; 2]) -> bool,
) -> Vec<Direction> {
    if (0..=4).contains(&mode) {
        return candidate(diff, mode);
    }
    if mode != -1 {
        return Vec::new();
    }
    for m in 0..=4 {
        let path = candidate(diff, m);
        let mut travelled = [0, 0];
        if m == 4
            || !path.iter().take(path.len().saturating_sub(1)).any(|d| {
                travelled = add(travelled, d.step());
                blocked(travelled)
            })
        {
            return path;
        }
    }
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use Direction::{North, West};

    #[test]
    fn bends_and_automatic_collision_fallback() {
        // With equal positive differences, the first mode prefers X and the
        // second prefers Z. A blocked first X step selects the Z route.
        let horizontal = vec![West, West, North, North];
        let vertical = vec![North, North, West, West];
        assert_eq!(route([2, 2], 0, |_| true), horizontal);
        assert_eq!(route([2, 2], 1, |_| true), vertical);
        assert_eq!(route([2, 2], -1, |p| p == [-1, 0]), vertical);
        // A source endpoint is not an obstacle, since the path terminates there.
        assert_eq!(route([2, 2], -1, |p| p == [-2, -2]), horizontal);
    }

    #[test]
    fn all_locked_paths_end_at_source_for_signed_offsets() {
        for x in -8..=8 {
            for z in -8..=8 {
                for mode in 0..=4 {
                    let path = route([x, z], mode, |_| false);
                    assert_eq!(path.iter().fold([0, 0], |a, d| add(a, d.step())), [-x, -z]);
                    assert_eq!(path.len(), (x.abs() + z.abs()) as usize);
                }
            }
        }
    }
}
