//! Shared logical canopy forage for the 2.0.2 Relicheirus and Atlatitan.
use std::collections::HashMap;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{
        BlockUpdate, EntityChange, SET_BODY_YAW, SET_HEAD_YAW, SET_MOTION, SET_YAW, UPDATE_CLIENTS,
        UPDATE_NEIGHBORS,
    },
    content::{Content, World, WorldExtension},
    effects::{self, SOUND_BLOCKS},
    entities::{self, EntitiesExtension, Entity},
    mob_ai::{self, Goal, MobAiExtension, StatefulGoal, goal_control},
    mobs::{self, MobsExtension},
    tags,
};

use crate::CONTENT;

const ATL: &str = "alexscaves:atlatitan";
const REL: &str = "alexscaves:relicheirus";
const NIBBLES: &str = "alexscaves:relicheirus_nibbles";
const LOGS: &str = "alexscaves:relicheirus_knockable_logs";

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    for ext in [
        WorldExtension::GameTime,
        WorldExtension::Destroy,
        WorldExtension::DescribeState,
        WorldExtension::DimensionMinimumY,
        WorldExtension::CompareTransition,
    ] {
        content.require_extension(ext)?;
    }
    for ext in [EntitiesExtension::CombatRandom, EntitiesExtension::Movement] {
        entities::require()?.require_extension(ext)?;
    }
    mobs::require()?.require_extension(MobsExtension::AgeAndBreeding)?;
    tags::require()?;
    effects::require()?.require_block_break_sound()?;
    mob_ai::require()?.require_extension(MobAiExtension::NavigationQueries)?;
    mob_ai::require_stateful_goals()?;
    Ok(())
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let goals =
        mob_ai::require_stateful_goals().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (kind, priority) in [(ATL, 5), (REL, 6)] {
        goals.add::<Forage>(
            reg,
            &Goal {
                kind,
                key: 0xd32b_d03e_d179_6aa5,
                priority,
                controls: goal_control::MOVE | goal_control::LOOK | goal_control::JUMP,
            },
        )?;
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct Diet {
    tall: bool,
    baby: bool,
}

impl Diet {
    fn observed(mob: Entity<'_>) -> Option<Self> {
        let api = mobs::require().ok()?;
        let id = crate::mob_catalog::logical_entity_id(mob);
        if !matches!(id, ATL | REL) || !api.passengers(mob).is_empty() {
            return None;
        }
        Some(Self {
            tall: id == ATL,
            baby: api.age(mob)? < 0,
        })
    }

    fn heights(self) -> std::ops::Range<i32> {
        match (self.tall, self.baby) {
            (true, true) => 0..3,
            (false, true) => 0..2,
            (true, false) => 4..20,
            (false, false) => 4..7,
        }
    }

    fn search(self) -> (i32, i32, i32) {
        // AtlatitanNibbleTreesGoal changes MoveToBlock's verticalSearchStart
        // according to the actual actor's age before each native search.
        if self.tall {
            (30, if self.baby { 3 } else { 6 }, 16)
        } else {
            (20, 0, 6)
        }
    }

    fn accepts(self, elapsed: i64) -> bool {
        if self.tall {
            elapsed == 20
        } else {
            matches!(elapsed, 8 | 16 | 24)
        }
    }

    fn stops(self) -> i64 {
        if self.tall { 35 } else { 30 }
    }
}

#[derive(Default)]
struct Forage {
    next: i64,
    target: Option<Pos>,
    arrived: Option<i64>,
    began: i64,
    tried: Option<i64>,
    reach_after: i64,
}

impl StatefulGoal for Forage {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Some(now), Some(diet), Some(view)) =
            (world.game_time(), Diet::observed(mob), mob.view())
        else {
            return false;
        };
        if now < self.next {
            return false;
        }
        let (min, range) = if diet.tall { (200, 200) } else { (220, 500) };
        self.next = now + min + i64::from(mob.combat_random_int(range).unwrap_or(0));
        let [x, y, z] = view.position.map(|v| v.floor() as i32);
        self.target = locate(world, Pos { x, y, z }, diet);
        self.arrived = None;
        self.tried = None;
        self.began = now;
        self.target.is_some()
    }

    fn start(&mut self, world: World<'_>, mob: Entity<'_>) {
        self.reach_after = self.began + 50;
        if let (Some(target), Some(diet), Some(view), Ok(ai)) = (
            self.target,
            Diet::observed(mob),
            mob.view(),
            mob_ai::require(),
        ) && let Some((stand, _, _)) = stance(world, target, view.position, diet)
        {
            ai.walk_to(mob, stand, 1.0);
        }
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Some(diet), Some(now), Some(target)) =
            (Diet::observed(mob), world.game_time(), self.target)
        else {
            return false;
        };
        now - self.began <= 1_200
            && self.arrived.is_none_or(|start| now - start < diet.stops())
            && nibbleable(world, target)
    }

    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        self.target = None;
        self.arrived = None;
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(diet), Some(now), Some(target), Ok(ai), Some(view)) = (
            Diet::observed(mob),
            world.game_time(),
            self.target,
            mob_ai::require(),
            mob.view(),
        ) else {
            return;
        };
        let Some((stand, locked, yaw)) = stance(world, target, view.position, diet) else {
            return;
        };
        if now >= self.reach_after {
            self.reach_after = now + 50 + i64::from(mob.combat_random_int(100).unwrap_or(0));
            // The released selector does not skip ahead to a later leaf based
            // on an eager path check. It approaches the chosen site first and
            // abandons that goal if the periodic native end-node test fails.
            if ai.navigation_reaches(mob, stand, 3.0_f32.sqrt()) != Some(true) {
                self.target = None;
                return;
            }
        }
        let dx = stand[0] - view.position[0];
        let dz = stand[2] - view.position[2];
        let approach = if diet.tall {
            // Released floor(14 * 0.15F) for the genuine young Atlatitan.
            if diet.baby { 2.0 } else { 14.0 }
        } else {
            4.0
        };
        if self.arrived.is_none() && dx * dx + dz * dz >= approach {
            if (now - self.began) % 20 <= 1 {
                ai.walk_to(mob, stand, 1.0);
            }
            return;
        }
        let turn = crate::mob_catalog::turn(view.body_yaw, yaw, 20.0);
        mob.change(&EntityChange {
            mask: SET_YAW | SET_BODY_YAW | SET_HEAD_YAW | SET_MOTION,
            yaw: turn,
            body_yaw: turn,
            head_yaw: turn,
            motion: [
                view.motion[0] + (locked[0] - view.position[0]).clamp(-1., 1.) * 0.1,
                view.motion[1],
                view.motion[2] + (locked[2] - view.position[2]).clamp(-1., 1.) * 0.1,
            ],
            ..Default::default()
        });
        let lock_delta = [locked[0] - view.position[0], locked[2] - view.position[2]];
        let lock_sq = lock_delta.into_iter().map(|v| v * v).sum::<f64>();
        let yaw_left = (yaw - turn + 180.).rem_euclid(360.) - 180.;
        if lock_sq >= approach || yaw_left.abs() >= 7.0 {
            ai.walk_to(mob, locked, 1.0);
            return;
        }
        ai.stop(mob);
        let start = *self.arrived.get_or_insert(now);
        if diet.accepts(now - start) && self.tried != Some(now) {
            self.tried = Some(now);
            chew(world, target);
        }
    }
}

#[derive(Clone, Copy)]
enum CanopyCell {
    Food,
    AirOrLog,
    Barrier,
    Unknown,
}

// The released young dinosaur limits count the target food and each
// following food, air or knockable-log cell down to the first other
// loaded block or world minimum. Unknown cells cannot prove a short column.
fn short_canopy_food(
    minimum: i32,
    food: Pos,
    maximum: i32,
    cell_at: &mut impl FnMut(Pos) -> Option<CanopyCell>,
) -> bool {
    let mut height = 0;
    let mut y = food.y;
    while y > minimum {
        match cell_at(Pos { y, ..food }) {
            Some(CanopyCell::Food | CanopyCell::AirOrLog) => {
                height += 1;
                if height > maximum {
                    return false;
                }
                y -= 1;
            }
            Some(CanopyCell::Barrier) => return true,
            Some(CanopyCell::Unknown) | None => return false,
        }
    }
    true
}

fn locate(world: World<'_>, at: Pos, diet: Diet) -> Option<Pos> {
    let content = *CONTENT.get()?;
    let tag = tags::require().ok()?;
    let min = world.min_y()?;
    let heights = diet.heights();
    let (radius, vertical_start, vertical_limit) = diet.search();
    // The same loaded palette states recur throughout a real forest. Cache
    // the tag classification only for this one search, not between AI ticks.
    let mut classifications = HashMap::new();
    let mut cell_at = |pos| {
        let state = world.block_state(pos)?;
        Some(*classifications.entry(state).or_insert_with(|| {
            let Some(selector) = content.describe_state(state) else {
                return CanopyCell::Unknown;
            };
            let block = base(&selector);
            if tag.contains("block", NIBBLES, block) {
                CanopyCell::Food
            } else if air(block) || tag.contains("block", LOGS, block) {
                CanopyCell::AirOrLog
            } else {
                CanopyCell::Barrier
            }
        }))
    };
    for dy in alternating(vertical_start, vertical_limit) {
        let y = at.y + dy - 1;
        if y < min {
            continue;
        }
        for ring in 0..radius {
            for (dx, dz) in perimeter(ring) {
                let pos = Pos {
                    x: at.x + dx,
                    y,
                    z: at.z + dz,
                };
                if !matches!(cell_at(pos), Some(CanopyCell::Food)) {
                    continue;
                }
                if diet.baby {
                    if short_canopy_food(min, pos, heights.end - 1, &mut cell_at) {
                        return Some(pos);
                    }
                    continue;
                }
                let mut bottom = pos.y;
                while bottom > min && pos.y - bottom < heights.end {
                    if !matches!(
                        cell_at(Pos { y: bottom, ..pos }),
                        Some(CanopyCell::Food | CanopyCell::AirOrLog)
                    ) {
                        break;
                    }
                    bottom -= 1;
                }
                if heights.contains(&(pos.y - bottom)) {
                    return Some(pos);
                }
            }
        }
    }
    None
}

pub(crate) fn alternating(start: i32, limit: i32) -> impl Iterator<Item = i32> {
    std::iter::successors(Some(start), move |&n| {
        let next = if n > 0 { -n } else { 1 - n };
        (next <= limit).then_some(next)
    })
}

pub(crate) fn perimeter(ring: i32) -> impl Iterator<Item = (i32, i32)> {
    // MoveToBlock visits the middle of each +Z edge before its mirrored -Z
    // edge; for corner columns it walks Z from zero in the same alternation.
    alternating(0, ring).flat_map(move |x| {
        let start = if x.abs() < ring { ring } else { 0 };
        alternating(start, ring).map(move |z| (x, z))
    })
}

pub(crate) fn relicheirus_stance(
    world: World<'_>,
    tree: Pos,
    actor: [f64; 3],
) -> Option<([f64; 3], [f64; 3], f32)> {
    stance(
        world,
        tree,
        actor,
        Diet {
            tall: false,
            baby: false,
        },
    )
}

fn stance(
    world: World<'_>,
    tree: Pos,
    actor: [f64; 3],
    diet: Diet,
) -> Option<([f64; 3], [f64; 3], f32)> {
    let block = describe(world, tree)?;
    let delta = [
        f64::from(tree.x) + 0.5 - actor[0],
        f64::from(tree.z) + 0.5 - actor[2],
    ];
    let yaw = if base(&block) == "alexscaves:pewen_branch" {
        f64::from(
            block
                .split(['[', ',', ']'])
                .find_map(|p| p.strip_prefix("rotation="))?
                .parse::<u8>()
                .ok()?,
        ) * 45.
    } else {
        -delta[0].atan2(delta[1]).to_degrees()
    };
    let heading = ((yaw / 90. + 0.5).floor() as i32).rem_euclid(4) as usize;
    let [dx, dz] = [[0, 1], [-1, 0], [0, -1], [1, 0]][heading];
    let floating = air(base(&describe(
        world,
        Pos {
            y: tree.y - 1,
            ..tree
        },
    )?));
    let reach = if diet.tall {
        // Released stand floor(13 * 0.15F), lock floor(14 * 0.15F) - 1.
        if diet.baby { 1 } else { 14 }
    } else {
        4
    };
    let offset = reach - i32::from(floating);
    let fixed = if diet.tall && diet.baby {
        offset
    } else {
        offset - if diet.tall { 1 } else { 2 }
    };
    let point = |length| {
        [
            f64::from(tree.x - dx * length) + 0.5,
            actor[1].trunc(),
            f64::from(tree.z - dz * length) + 0.5,
        ]
    };
    Some((point(offset), point(fixed), heading as f32 * 90.))
}

fn nibbleable(world: World<'_>, at: Pos) -> bool {
    describe(world, at).is_some_and(|block| {
        tags::require().is_ok_and(|t| t.contains("block", NIBBLES, base(&block)))
    })
}

fn chew(world: World<'_>, at: Pos) {
    let Some(state) = world.block_state(at) else {
        return;
    };
    if !nibbleable(world, at) || !world.destroy(at, false) {
        return;
    }
    // The leased actor's native break path does not deliver the transient
    // vanilla break sound to a stock observer. Use the released material's
    // actual break sound once per accepted nibble, not a custom stand-in.
    if let Ok(fx) = effects::require() {
        fx.play_block_break_sound(
            world,
            [at.x, at.y, at.z].map(|v| f64::from(v) + 0.5),
            state,
            SOUND_BLOCKS,
            1.,
            0.8,
        );
    }
    let Some(replacement) = world.block_state(at) else {
        return;
    };
    // Replant the exact 2.0.2 block image, without loot. Leave a synchronous
    // neighbor reaction intact instead of restoring over a new solid block.
    if describe(world, at).is_some_and(|id| {
        air(base(&id)) || matches!(base(&id), "minecraft:water" | "minecraft:lava")
    }) {
        world.compare_transition(
            BlockUpdate {
                position: at,
                state,
                flags: UPDATE_CLIENTS | UPDATE_NEIGHBORS,
            },
            replacement,
            None,
        );
    }
}

fn describe(world: World<'_>, pos: Pos) -> Option<String> {
    CONTENT.get()?.describe_state(world.block_state(pos)?)
}

fn base(selector: &str) -> &str {
    selector.split('[').next().unwrap_or_default()
}
fn air(id: &str) -> bool {
    matches!(
        id,
        "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_released_stature_accepts_its_own_canopy_height() {
        let adult_relic = Diet {
            tall: false,
            baby: false,
        };
        let adult_atl = Diet {
            tall: true,
            baby: false,
        };
        assert!(!adult_relic.heights().contains(&3));
        assert!(adult_relic.heights().contains(&6));
        assert!(!adult_relic.heights().contains(&7));
        assert!(adult_atl.heights().contains(&19));
        assert!(!adult_atl.heights().contains(&20));
        let baby_relic = Diet {
            baby: true,
            ..adult_relic
        };
        assert!(baby_relic.heights().contains(&0));
        assert!(baby_relic.heights().contains(&1));
        assert!(!baby_relic.heights().contains(&2));
        let baby_atl = Diet {
            baby: true,
            ..adult_atl
        };
        assert!(baby_atl.heights().contains(&0));
        assert!(baby_atl.heights().contains(&1));
        assert!(baby_atl.heights().contains(&2));
        assert!(!baby_atl.heights().contains(&3));
    }

    #[test]
    fn young_relicheirus_only_accepts_the_loaded_one_cell_food_column() {
        let food = Pos { x: 8, y: 12, z: 4 };
        let below = Pos { y: 11, ..food };
        assert!(short_canopy_food(12, food, 1, &mut |_| {
            panic!("minimum-height food has no lower cell")
        }));
        for (cell, accepted) in [
            (Some(CanopyCell::Barrier), true),
            (Some(CanopyCell::Food), false),
            (Some(CanopyCell::AirOrLog), false),
            (Some(CanopyCell::Unknown), false),
            (None, false),
        ] {
            assert_eq!(
                short_canopy_food(0, food, 1, &mut |pos| {
                    if pos == food {
                        Some(CanopyCell::Food)
                    } else {
                        assert_eq!(pos, below);
                        cell
                    }
                }),
                accepted
            );
        }
    }

    #[test]
    fn young_atlatitan_only_accepts_zero_one_or_two_known_canopy_cells() {
        let food = Pos { x: 8, y: 12, z: 4 };
        assert!(short_canopy_food(12, food, 2, &mut |_| {
            panic!("minimum-height food has no lower cell")
        }));
        for (lower, third, accepted) in [
            (Some(CanopyCell::Barrier), None, true),
            (Some(CanopyCell::AirOrLog), Some(CanopyCell::Barrier), true),
            (Some(CanopyCell::Food), Some(CanopyCell::Barrier), true),
            (Some(CanopyCell::AirOrLog), Some(CanopyCell::Food), false),
            (Some(CanopyCell::Unknown), None, false),
            (None, None, false),
            (Some(CanopyCell::AirOrLog), None, false),
        ] {
            assert_eq!(
                short_canopy_food(0, food, 2, &mut |pos| {
                    match food.y - pos.y {
                        0 => Some(CanopyCell::Food),
                        1 => lower,
                        2 => third,
                        _ => panic!("short canopy check exceeded the threshold"),
                    }
                }),
                accepted
            );
        }
    }

    #[test]
    fn released_ring_starts_at_positive_z_and_visits_each_cell_once() {
        assert_eq!(
            perimeter(1).collect::<Vec<_>>(),
            [
                (0, 1),
                (0, -1),
                (1, 0),
                (1, 1),
                (1, -1),
                (-1, 0),
                (-1, 1),
                (-1, -1)
            ]
        );
        assert_eq!(perimeter(0).collect::<Vec<_>>(), [(0, 0)]);
        assert_eq!(alternating(3, 4).collect::<Vec<_>>(), [3, -3, 4, -4]);
        assert_eq!(alternating(0, 2).collect::<Vec<_>>(), [0, 1, -1, 2, -2]);
    }

    #[test]
    fn real_released_chew_beats_do_not_share_a_cadence() {
        let relic = Diet {
            tall: false,
            baby: false,
        };
        let atl = Diet {
            tall: true,
            baby: false,
        };
        assert_eq!(
            (1..relic.stops())
                .filter(|t| relic.accepts(*t))
                .collect::<Vec<_>>(),
            [8, 16, 24]
        );
        assert_eq!(
            (1..atl.stops())
                .filter(|t| atl.accepts(*t))
                .collect::<Vec<_>>(),
            [20]
        );
    }
}
