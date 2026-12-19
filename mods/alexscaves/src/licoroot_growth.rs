//! Bonemeal-grown Licoroot; intentionally no random growth by the pinned CaveSaplingBlock flag.
use std::collections::HashMap;

use moddedmc_api::{
    Pos,
    content::{BlockUpdate, UPDATE_ALL, World},
    fluid_world, tags,
};

const SPROUT: [&str; 2] = [
    "alexscaves:licoroot_sprout[stage=0]",
    "alexscaves:licoroot_sprout[stage=1]",
];
const GROUND: [&str; 3] = [
    "alexscaves:block_of_chocolate",
    "alexscaves:block_of_frosted_chocolate",
    "alexscaves:cake_layer",
];
// ACMath.HORIZONTAL_DIRECTIONS order matters: the fallback rolls only the first three.
const DIRECTIONS: [[i32; 3]; 4] = [[0, 0, -1], [1, 0, 0], [0, 0, 1], [-1, 0, 0]];

#[derive(Clone, Copy)]
enum Part {
    Root(&'static str),
    Vine { tip: bool },
}

struct Plan<'a> {
    world: World<'a>,
    by_pos: HashMap<Pos, (u32, Part)>,
    seed: Pos,
    expected: u32,
}

impl Plan<'_> {
    fn writable(&self, p: Pos) -> Option<u32> {
        if self
            .by_pos
            .get(&p)
            .is_some_and(|(_, part)| matches!(part, Part::Root(_)))
        {
            return None;
        }
        let c = fluid_world::require().ok()?.inspect(self.world, p)?;
        let s = crate::CONTENT.get()?.describe_state(c.state)?;
        let id = s.split('[').next()?;
        let replaceable = c.replaceable
            || (p == self.seed && c.state == self.expected)
            || matches!(
                id,
                "minecraft:air"
                    | "minecraft:cave_air"
                    | "minecraft:void_air"
                    | "alexscaves:licoroot_vine"
            );
        (replaceable
            && c.fluid.is_none()
            && !tags::require()
                .ok()?
                .contains("block", "alexscaves:unmovable", id))
        .then_some(c.state)
    }

    fn place(&mut self, at: Pos, part: Part) -> Option<()> {
        let old = self.writable(at)?;
        self.by_pos.insert(at, (old, part));
        Some(())
    }

    fn int(&self, bound: i32) -> Option<i32> {
        self.world.random_int(bound)
    }

    fn vine(&mut self, from: Pos) -> Option<()> {
        if self.world.random_float()? >= 0.8 {
            return Some(());
        }
        let max = 1 + self.int(4)?;
        let mut tip = None;
        for dy in 1..=max {
            let at = from.offset(0, -dy, 0);
            if self.place(at, Part::Vine { tip: false }).is_none() {
                break;
            }
            tip = Some(at);
        }
        if let Some(at) = tip {
            let (_, part) = self.by_pos.get_mut(&at)?;
            *part = Part::Vine { tip: true };
        }
        Some(())
    }

    fn branch(
        &mut self,
        from: Pos,
        length: i32,
        [x, _, z]: [i32; 3],
        up: bool,
        split: bool,
    ) -> Option<()> {
        let dy = if up { 1 } else { -1 };
        let directions = [[x, 0, z], [0, dy, 0], [-x, 0, -z], [0, -dy, 0]];
        let mut ordinal = 0;
        let mut at = from.offset(x, 0, z);
        let mut moves = 0;
        let mut forked = false;
        for _ in 0..length {
            if self.writable(at).is_none() {
                break;
            }
            let [dx, dy, _] = directions[ordinal];
            if split && dy != 0 && !forked && self.world.random_float()? < 0.6 {
                forked = true;
                self.branch(at, (length - 2).max(2), [x, 0, z], !up, false)?;
            }
            if self.world.random_float()? < 0.8 && moves >= length / 4 + i32::from(ordinal == 0) {
                moves = 0;
                ordinal = (ordinal + 1) % 4;
            } else {
                moves += 1;
                self.vine(at)?;
                let axis = if dy != 0 {
                    "y"
                } else if dx != 0 {
                    "x"
                } else {
                    "z"
                };
                self.place(at, Part::Root(axis))?;
            }
            let [x, y, z] = directions[ordinal];
            at = at.offset(x, y, z);
        }
        Some(())
    }

    fn tree(&mut self, root: Pos) -> Option<()> {
        let mid = 5 + self.int(5)?;
        let height = mid + 4 + self.int(7)?;
        for dy in 0..height {
            self.writable(root.offset(0, dy, 0))?;
        }
        for dx in -2..=2 {
            for dy in -1..=1 {
                for dz in -2..=2 {
                    self.writable(root.offset(dx, height + dy, dz))?;
                }
            }
        }
        for [x, _, z] in DIRECTIONS {
            if self.int(2)? == 1 {
                let start = mid - 1 - self.int(1)?;
                for distance in 0..mid + 2 {
                    if self
                        .place(root.offset(x, start - distance, z), Part::Root("y"))
                        .is_none()
                    {
                        break;
                    }
                }
            }
        }
        for dy in 0..height {
            self.place(root.offset(0, dy, 0), Part::Root("y"))?;
        }
        let mut planned = false;
        for direction in DIRECTIONS {
            if self.int(2)? == 1 {
                let length = 8 + self.int(8)?;
                self.branch(
                    root.offset(0, height - 1 - self.int(2)?, 0),
                    length,
                    direction,
                    self.int(2)? == 0,
                    self.int(2)? == 1,
                )?;
                planned = true;
            }
        }
        if !planned {
            let length = 8 + self.int(8)?;
            let from = root.offset(0, height - 1 - self.int(2)?, 0);
            self.branch(
                from,
                length,
                DIRECTIONS[self.int(3)? as usize],
                self.int(2)? == 0,
                self.int(2)? == 1,
            )?;
        }
        Some(())
    }
}

fn grow(world: World<'_>, pos: Pos, state: u32) -> Option<()> {
    let content = crate::CONTENT.get()?;
    let support = fluid_world::require()
        .ok()?
        .inspect(world, pos.offset(0, -1, 0))?;
    let id = content.describe_state(support.state)?;
    if !GROUND.contains(&id.split('[').next()?) {
        return None;
    }
    let mut plan = Plan {
        world,
        by_pos: HashMap::new(),
        seed: pos,
        expected: state,
    };
    plan.tree(pos)?;
    let mut changes: Vec<_> = plan.by_pos.into_iter().collect();
    // Roots first; downward vines are then laid from their support toward the tip.
    changes.sort_by_key(|(p, (_, part))| {
        (
            matches!(part, Part::Vine { .. }),
            std::cmp::Reverse(p.y),
            p.x,
            p.z,
        )
    });
    let resolved = changes
        .into_iter()
        .map(|(at, (old, part))| {
            let next = match part {
                Part::Root(axis) => content.state(&format!("alexscaves:licoroot[axis={axis}]"))?,
                Part::Vine { tip } => content.state(&format!(
                    "alexscaves:licoroot_vine[end={tip},facing=down,waterlogged=false]"
                ))?,
            };
            Some((at, old, next))
        })
        .collect::<Option<Vec<_>>>()?;
    for (at, old, next) in resolved {
        if old != next
            && !world.compare_transition(
                BlockUpdate {
                    position: at,
                    state: next,
                    flags: UPDATE_ALL,
                },
                old,
                None,
            )
        {
            return None;
        }
    }
    Some(())
}

pub(crate) fn bonemeal(world: World<'_>, pos: Pos, state: u32) -> Option<bool> {
    let content = crate::CONTENT.get()?;
    let young = content.state(SPROUT[0])?;
    let mature = content.state(SPROUT[1])?;
    if state != young && state != mature {
        return None;
    }
    if world.random_float()? < 0.45 {
        if state == young {
            world.compare_state(pos, state, mature);
        } else {
            grow(world, pos, state);
        }
    }
    Some(true)
}
