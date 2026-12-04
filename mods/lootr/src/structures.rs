//! Structure policies use the released tag names and loaded chunk bounds.
use moddedmc_api::{Pos, abi::StructureBounds, content::World, tags::Tags};

const REGISTRY: &str = "worldgen/structure";
const BLACKLIST: &str = "lootr:blacklist";
const WHITELIST: &str = "lootr:whitelist";
pub(crate) const REFRESH: &str = "lootr:refresh";
pub(crate) const DECAY: &str = "lootr:decay";

fn contains(bounds: StructureBounds, pos: Pos, padding: i64) -> bool {
    [
        (bounds.min.x, bounds.max.x, pos.x),
        (bounds.min.y, bounds.max.y, pos.y),
        (bounds.min.z, bounds.max.z, pos.z),
    ]
    .into_iter()
    .all(|(min, max, p)| {
        i64::from(min) - padding <= i64::from(p) && i64::from(p) <= i64::from(max) + padding
    })
}

fn start_matches(id: &str, bounds: StructureBounds, pos: Pos) -> bool {
    if contains(bounds, pos, 8) {
        return true;
    }
    if id != "minecraft:desert_pyramid" {
        return false;
    }
    // Java BoundingBox#getCenter uses min + inclusive span / 2.
    let center = |min: i32, max: i32| i64::from(min) + (i64::from(max) - i64::from(min) + 1) / 2;
    let x = i64::from(pos.x) - center(bounds.min.x, bounds.max.x);
    let y = i64::from(pos.y) - center(bounds.min.y, bounds.max.y);
    let z = i64::from(pos.z) - center(bounds.min.z, bounds.max.z);
    (-5..=5).contains(&x) && (-30..=4).contains(&y) && (-5..=4).contains(&z)
}

fn matches_members(
    world: World<'_>,
    pos: Pos,
    members: &[String],
    piecewise: bool,
) -> Option<bool> {
    let mut unavailable = false;
    for id in members {
        for index in 0.. {
            let mut start = StructureBounds::default();
            let count = world.structure_bounds_at(pos, id, index, &mut start, &mut []);
            match count {
                -2 => return Some(false),
                -3 => break,
                0.. => {}
                _ => {
                    unavailable = true;
                    break;
                }
            }
            if start_matches(id, start, pos) {
                return Some(true);
            }
            if piecewise && count > 0 {
                let mut pieces = vec![StructureBounds::default(); count as usize];
                if world.structure_bounds_at(pos, id, index, &mut start, &mut pieces) != count {
                    unavailable = true;
                    break;
                }
                if pieces.into_iter().any(|piece| contains(piece, pos, 8)) {
                    return Some(true);
                }
            }
        }
    }
    (!unavailable).then_some(false)
}

pub(crate) fn enabled(tags: Tags, tag: &str) -> bool {
    tags.values(REGISTRY, tag)
        .is_some_and(|ids| !ids.is_empty())
}

pub(crate) fn matches(tags: Tags, world: World<'_>, pos: Pos, tag: &str, piecewise: bool) -> bool {
    tags.values(REGISTRY, tag)
        .is_some_and(|ids| matches_members(world, pos, &ids, piecewise) == Some(true))
}

pub(crate) fn conversion_allowed(
    tags: Tags,
    world: World<'_>,
    pos: Pos,
    piecewise: bool,
) -> Option<bool> {
    // The released Java code uses the first nonempty tag and negates BOTH
    // membership checks, including the misleadingly named whitelist.
    for tag in [BLACKLIST, WHITELIST] {
        let members = tags.values(REGISTRY, tag).unwrap_or_default();
        if !members.is_empty() {
            return matches_members(world, pos, &members, piecewise).map(|matched| !matched);
        }
    }
    Some(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_padding_and_desert_pyramid_basement_follow_release() {
        let bounds = StructureBounds {
            min: Pos { x: 0, y: 64, z: 0 },
            max: Pos {
                x: 20,
                y: 80,
                z: 20,
            },
        };
        assert!(start_matches(
            "minecraft:igloo",
            bounds,
            Pos { x: 28, y: 64, z: 0 }
        ));
        assert!(!start_matches(
            "minecraft:igloo",
            bounds,
            Pos { x: 29, y: 64, z: 0 }
        ));
        let basement = Pos {
            x: 10,
            y: 43,
            z: 10,
        };
        assert!(start_matches("minecraft:desert_pyramid", bounds, basement));
        assert!(!start_matches("minecraft:igloo", bounds, basement));
    }
}
