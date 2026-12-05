//! Ignivorus' passive tree destruction, from DragonDestructionManager.
use std::collections::{HashMap, HashSet, VecDeque};

use moddedmc_api::{
    Pos,
    abi::EntityBody,
    content::{UNLOADED_STATE, World},
    entities::{ENTITY_ALIVE, Entity},
};

const MAX_LOGS: usize = 192;
const MAX_LEAVES: usize = 768;
const MAX_DISTANCE: u8 = 6;
const FACES: [(i32, i32, i32); 6] = [
    (0, -1, 0),
    (0, 1, 0),
    (0, 0, -1),
    (0, 0, 1),
    (-1, 0, 0),
    (1, 0, 0),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TreeBlock {
    Other,
    Log,
    Leaf {
        persistent: bool,
        distance: Option<u8>,
    },
}

impl TreeBlock {
    fn natural_leaf(self, depth: u8) -> bool {
        matches!(self, Self::Leaf { persistent: false, distance }
            if depth == 0 || distance.is_none_or(|d| d == depth))
    }
}

fn classify(selector: &str, in_tag: impl Fn(&str, &str) -> bool) -> TreeBlock {
    let (id, props) = selector.split_once('[').unwrap_or((selector, ""));
    if in_tag("minecraft:logs", id) {
        return TreeBlock::Log;
    }
    if !in_tag("minecraft:leaves", id) {
        return TreeBlock::Other;
    }
    let mut persistent = false;
    let mut distance = None;
    for prop in props.trim_end_matches(']').split(',') {
        if let Some((key, value)) = prop.split_once('=') {
            match key {
                "persistent" => persistent = value == "true",
                "distance" => distance = value.parse().ok(),
                _ => {}
            }
        }
    }
    TreeBlock::Leaf {
        persistent,
        distance,
    }
}

fn offset(pos: Pos, (x, y, z): (i32, i32, i32)) -> Pos {
    Pos {
        x: pos.x + x,
        y: pos.y + y,
        z: pos.z + z,
    }
}

fn contact_cells(body: EntityBody, motion: [f64; 3]) -> Vec<Pos> {
    let reach = (0.25 * (body.max[0] - body.min[0])).max(0.75);
    let speed = motion[0].hypot(motion[2]);
    let probe = if speed > 0.01 {
        let length = (0.5 + 2.0 * speed).min(1.5);
        [motion[0] / speed * length, 0.0, motion[2] / speed * length]
    } else {
        [0.0; 3]
    };
    let inflate = [reach, 0.25, reach];
    let low = |i: usize| (body.min[i] - inflate[i] + probe[i].min(0.0)).floor() as i32;
    let high = |i: usize| (body.max[i] + inflate[i] + probe[i].max(0.0)).floor() as i32;
    let mut cells = Vec::new();
    // BlockPos.betweenClosed visits X first, then Y, then Z.
    for z in low(2)..=high(2) {
        for y in low(1)..=high(1) {
            for x in low(0)..=high(0) {
                cells.push(Pos { x, y, z });
            }
        }
    }
    cells
}

fn find_log(cells: &[Pos], block: &mut impl FnMut(Pos) -> TreeBlock) -> Option<Pos> {
    let mut leaf = None;
    for &pos in cells {
        let kind = block(pos);
        if kind == TreeBlock::Log {
            return Some(pos);
        }
        if leaf.is_none() && kind.natural_leaf(0) {
            leaf = Some(pos);
        }
    }
    let mut visited = HashSet::new();
    let mut queue = VecDeque::from([(leaf?, 0)]);
    while let Some((pos, depth)) = queue.pop_front() {
        if visited.len() >= MAX_LEAVES {
            break;
        }
        if depth > MAX_DISTANCE || !visited.insert(pos) {
            continue;
        }
        match block(pos) {
            TreeBlock::Log => return Some(pos),
            TreeBlock::Leaf { .. } => {
                queue.extend(FACES.map(|face| (offset(pos, face), depth + 1)));
            }
            TreeBlock::Other => {}
        }
    }
    None
}

fn gather_tree(cells: &[Pos], mut block: impl FnMut(Pos) -> TreeBlock) -> (Vec<Pos>, Vec<Pos>) {
    let Some(origin) = find_log(cells, &mut block) else {
        return (Vec::new(), Vec::new());
    };
    let mut logs = Vec::new();
    let mut visited = HashSet::from([origin]);
    let mut queue = VecDeque::from([origin]);
    while let Some(pos) = queue.pop_front() {
        if logs.len() >= MAX_LOGS {
            break;
        }
        if block(pos) != TreeBlock::Log {
            continue;
        }
        logs.push(pos);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    let next = offset(pos, (dx, dy, dz));
                    if visited.insert(next) && block(next) == TreeBlock::Log {
                        queue.push_back(next);
                    }
                }
            }
        }
    }
    if logs.len() < 2 {
        return (Vec::new(), Vec::new());
    }
    let mut leaves = Vec::new();
    let mut visited = HashSet::new();
    let mut queue = VecDeque::new();
    for &pos in &logs {
        queue.extend(FACES.map(|face| (offset(pos, face), 1)));
    }
    while let Some((pos, depth)) = queue.pop_front() {
        if leaves.len() >= MAX_LEAVES {
            break;
        }
        if depth > MAX_DISTANCE || !visited.insert(pos) || !block(pos).natural_leaf(depth) {
            continue;
        }
        leaves.push(pos);
        queue.extend(FACES.map(|face| (offset(pos, face), depth + 1)));
    }
    (logs, leaves)
}

/// Called by the adult-only ambient tick, including when mounted or out of combat.
pub fn tick(world: World<'_>, mob: Entity<'_>, motion: [f64; 3]) {
    if mob.flags() & ENTITY_ALIVE == 0
        || !mob
            .age()
            .is_some_and(|age| age.wrapping_add(mob.id()).rem_euclid(3) == 0)
        || !crate::config::gameplay("dragonGriefingEnabled")
        || !crate::MOBS
            .get()
            .is_some_and(|m| m.boolean_gamerule(world, "minecraft:mob_griefing") == Some(true))
    {
        return;
    }
    let (Some(body), Some(content), Some(tags)) =
        (mob.body(), crate::CONTENT.get(), crate::TAGS.get())
    else {
        return;
    };
    let mut kinds = HashMap::new();
    let mut blocks = HashMap::new();
    let (logs, leaves) = gather_tree(&contact_cells(body, motion), |pos| {
        *blocks.entry(pos).or_insert_with(|| {
            let mut state = [UNLOADED_STATE];
            if !world.read(&[pos], &mut state) || state[0] == UNLOADED_STATE {
                return TreeBlock::Other;
            }
            let kind = *kinds.entry(state[0]).or_insert_with(|| {
                content
                    .describe_state(state[0])
                    .map_or(TreeBlock::Other, |selector| {
                        classify(&selector, |tag, id| tags.contains("block", tag, id))
                    })
            });
            if kind != TreeBlock::Other && world.has_structure_piece_at(pos) == Some(false) {
                kind
            } else {
                TreeBlock::Other
            }
        })
    });
    for pos in leaves.into_iter().chain(logs) {
        // As in Java, recheck the protection immediately before the no-drop break.
        if world.has_structure_piece_at(pos) == Some(false) {
            world.destroy(pos, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: i32, y: i32, z: i32) -> Pos {
        Pos { x, y, z }
    }

    #[test]
    fn contact_leaf_finds_diagonal_logs_and_only_natural_matching_leaves() {
        let a = p(0, 0, 0);
        let b = p(1, 1, 0);
        let leaf = p(0, 1, 0);
        let next = p(0, 2, 0);
        let persistent = p(1, 2, 0);
        let blocks = HashMap::from([
            (a, TreeBlock::Log),
            (b, TreeBlock::Log),
            (
                leaf,
                TreeBlock::Leaf {
                    persistent: false,
                    distance: Some(1),
                },
            ),
            (
                next,
                TreeBlock::Leaf {
                    persistent: false,
                    distance: Some(2),
                },
            ),
            (
                persistent,
                TreeBlock::Leaf {
                    persistent: true,
                    distance: Some(1),
                },
            ),
        ]);
        let (logs, leaves) = gather_tree(&[leaf], |pos| {
            blocks.get(&pos).copied().unwrap_or(TreeBlock::Other)
        });
        assert_eq!(logs.len(), 2);
        assert!(logs.contains(&a) && logs.contains(&b));
        assert_eq!(leaves.len(), 2);
        assert!(leaves.contains(&leaf) && leaves.contains(&next));
    }

    #[test]
    fn protected_or_unavailable_cells_do_not_connect_trees() {
        let a = p(0, 0, 0);
        let protected = p(0, 1, 0);
        let b = p(0, 2, 0);
        let (logs, leaves) = gather_tree(&[a, protected], |pos| {
            if pos == a || pos == b {
                TreeBlock::Log
            } else {
                TreeBlock::Other
            }
        });
        assert!(logs.is_empty() && leaves.is_empty());
    }

    #[test]
    fn persistent_leaf_state_is_not_natural() {
        let leaf = classify(
            "minecraft:oak_leaves[distance=2,persistent=true,waterlogged=false]",
            |tag, _| tag == "minecraft:leaves",
        );
        assert!(!leaf.natural_leaf(0));
        let leaf = classify(
            "minecraft:oak_leaves[distance=2,persistent=false]",
            |tag, _| tag == "minecraft:leaves",
        );
        assert!(leaf.natural_leaf(2));
        assert!(!leaf.natural_leaf(1));
    }

    #[test]
    fn movement_extends_contact_in_travel_direction() {
        let body = EntityBody {
            min: [0.0; 3],
            max: [2.0; 3],
            input: [0.0; 3],
        };
        let still = contact_cells(body, [0.0; 3]);
        let moving = contact_cells(body, [1.0, 0.0, 0.0]);
        assert!(!still.contains(&p(4, 1, 1)));
        assert!(moving.contains(&p(4, 1, 1)));
        assert!(!moving.contains(&p(-2, 1, 1)));
    }
}
