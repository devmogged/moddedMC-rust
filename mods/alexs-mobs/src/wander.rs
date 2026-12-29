//! Shared stroll goals from Alex's Mobs. Only AnimalAIWanderRanged uses the full interval.
use moddedmc_api::{
    Pos, abi,
    block_path::{self, Passage, PathType},
    content::World,
    entities::Entity,
    mob_ai::{self, StatefulGoal},
    mobs,
};

#[derive(Default)]
pub(crate) struct Bottom {
    destination: [f64; 3],
    speed: f64,
}

// AnimalAISwimBottom.getPosition checks the water path rule alone when sampling,
// then both that rule and the fluid tag when scanning the chosen column.
fn bottom_target(
    mut sample: impl FnMut() -> Option<Pos>,
    rise_roll: impl FnOnce() -> Option<i32>,
    inspect: impl Fn(Pos) -> Option<Passage>,
) -> Option<[f64; 3]> {
    let mut target = sample();
    for _ in 0..10 {
        if target.is_none_or(|pos| inspect(pos).is_some_and(|p| p.pathfindable)) {
            break;
        }
        target = sample();
    }
    // The release draws the rise even on a failed search and keeps the last
    // non-null sample after ten retries, even if navigation later rejects it.
    let rise = 1 + rise_roll()?;
    let mut pos = target?;
    let swimmable = |at| inspect(at).map(|p| p.water && p.pathfindable);
    while pos.y > 1 && swimmable(pos)? {
        pos.y -= 1;
    }
    pos.y += 1;
    for _ in 0..rise {
        if !swimmable(pos)? {
            break;
        }
        pos.y += 1;
    }
    Some(pos.center())
}

impl StatefulGoal for Bottom {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Ok(m), Ok(ai), Ok(paths)) =
            (mobs::require(), mob_ai::require(), block_path::require())
        else {
            return false;
        };
        let Some(kind) = m.kind(mob) else {
            return false;
        };
        let Some((speed, interval)) = Self::release_parameters(kind) else {
            return false;
        };
        if !m.passengers(mob).is_empty()
            || ai.idle_ticks(mob).is_none_or(|ticks| ticks >= 100)
            || mob.combat_random_int((interval + 1) / 2) != Some(0)
        {
            return false;
        }
        let Some(at) = bottom_target(
            || {
                ai.random_ground_position(mob, 10, 7, false)
                    .map(Pos::from_coords)
            },
            || mob.combat_random_int(3),
            |pos| paths.inspect(world, pos, PathType::Water),
        ) else {
            return false;
        };
        self.destination = at;
        self.speed = speed;
        // EntitySeaBear$1 checks the animation only after the superclass draws and samples.
        can_move(kind, mob)
    }

    fn should_continue(&mut self, _: World<'_>, mob: Entity<'_>) -> bool {
        mob_ai::require().is_ok_and(|ai| ai.navigating(mob))
            && mobs::require().is_ok_and(|m| {
                m.passengers(mob).is_empty() && m.kind(mob).is_some_and(|kind| can_move(kind, mob))
            })
    }

    fn start(&mut self, _: World<'_>, mob: Entity<'_>) {
        if let Ok(ai) = mob_ai::require() {
            ai.walk_to(mob, self.destination, self.speed);
        }
    }

    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
    }
}

// BottomFeederAIWander targets the *floor*, not a random water cell
// above it like AnimalAISwimBottom. The turtle uses the same floor test.
fn floor_cell(
    mut p: Pos,
    air: impl Fn(Pos) -> bool,
    water: impl Fn(Pos) -> bool,
    dry: impl Fn(Pos) -> bool,
    occludes: impl Fn(Pos) -> bool,
) -> Option<[f64; 3]> {
    while p.y > 1 && (air(p) || water(p)) {
        p.y -= 1;
    }
    (water(p.offset(0, 1, 0)) && dry(p) && occludes(p)).then(|| p.center())
}

pub(super) fn seafloor(world: World<'_>, at: Pos) -> Option<[f64; 3]> {
    floor_cell(
        at,
        |p| {
            matches!(
                super::pack5::block_at(world, p).as_deref(),
                Some("minecraft:air" | "minecraft:cave_air" | "minecraft:void_air")
            )
        },
        |p| world.is_water(p),
        |p| world.fluid_id(p).as_deref() == Some("minecraft:empty"),
        |p| world.block_can_occlude(p) == Some(true),
    )
}

fn feeding_target(
    origin: Pos,
    mut draw: impl FnMut(i32) -> Option<i32>,
    floor: impl Fn(Pos) -> Option<[f64; 3]>,
) -> Option<[f64; 3]> {
    let mut selected = None;
    // Four-argument BottomFeederAIWander defaults to range five. The release
    // makes all 15 attempts even after a success and keeps the last valid one.
    for _ in 0..15 {
        let p = origin.offset(draw(5)? - 2, 3, draw(5)? - 2);
        if let Some(target) = floor(p) {
            selected = Some(target);
        }
    }
    selected
}

#[derive(Default)]
pub(crate) struct BottomFeeder(Bottom);

// EntityLobster's navigator rejects fluid-filled destinations.
// The native sampler returns only its winner, so a rejected draw ends this attempt.
fn lobster_land_target(
    candidate: Option<[f64; 3]>,
    dry: impl FnOnce(Pos) -> Option<bool>,
) -> Option<[f64; 3]> {
    candidate.filter(|&at| dry(Pos::from_coords(at)) == Some(true))
}

impl StatefulGoal for BottomFeeder {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Ok(m), Ok(ai)) = (mobs::require(), mob_ai::require()) else {
            return false;
        };
        let Some((speed, wet_interval, dry_interval)) =
            m.kind(mob).and_then(Self::release_parameters)
        else {
            return false;
        };
        let wet = mob.flags() & abi::ENTITY_IN_WATER != 0;
        let interval = if wet { wet_interval } else { dry_interval };
        if !m.passengers(mob).is_empty()
            || ai.idle_ticks(mob).is_none_or(|ticks| ticks >= 100)
            || mob.combat_random_int((interval + 1) / 2) != Some(0)
        {
            return false;
        }
        let destination = if wet {
            let Some(view) = mob.view() else {
                return false;
            };
            feeding_target(
                Pos::from_coords(view.position),
                |n| mob.combat_random_int(n),
                |p| seafloor(world, p),
            )
        } else {
            lobster_land_target(ai.random_ground_position(mob, 10, 7, false), |p| {
                world.with_fluid_id(p, |id| id == "minecraft:empty")
            })
        };
        let Some(destination) = destination else {
            return false;
        };
        self.0 = Bottom { destination, speed };
        true
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        self.0.should_continue(world, mob)
    }

    fn start(&mut self, world: World<'_>, mob: Entity<'_>) {
        self.0.start(world, mob);
    }

    fn stop(&mut self, world: World<'_>, mob: Entity<'_>) {
        self.0.stop(world, mob);
    }
}

#[derive(Default)]
pub(crate) struct Ranged {
    destination: [f64; 3],
    speed: f64,
}

pub(crate) fn in_water_or_bubble(world: World<'_>, mob: Entity<'_>) -> bool {
    mob.flags() & abi::ENTITY_IN_WATER != 0
        || mob.view().is_some_and(|view| {
            super::pack5::block_at(world, Pos::from_coords(view.position)).as_deref()
                == Some("minecraft:bubble_column")
        })
}

fn can_move(kind: &str, mob: Entity<'_>) -> bool {
    match kind {
        super::jerboa::JERBOA => super::jerboa::travel(mob).is_none(),
        super::pack3::KANGAROO => super::pack3::lifecycle_travel(mob).is_none(),
        super::rain_frog::KIND => super::rain_frog::travel(mob).is_none(),
        super::sea_bear::KIND => super::sea_bear::can_wander(mob),
        super::sugar_glider::KIND => super::sugar_glider::can_wander(mob),
        _ => true,
    }
}

impl StatefulGoal for Ranged {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Ok(m), Ok(ai)) = (mobs::require(), mob_ai::require()) else {
            return false;
        };
        let Some(kind) = m.kind(mob) else {
            return false;
        };
        let Some((interval, speed, horizontal, vertical)) = Self::release_parameters(kind) else {
            return false;
        };
        // Only the start predicate exempts a kangaroo carrying its joey.
        if (kind != super::pack3::KANGAROO && !m.passengers(mob).is_empty())
            || ai.idle_ticks(mob).is_none_or(|ticks| ticks >= 100)
            || !can_move(kind, mob)
            || mob.combat_random_int(interval) != Some(0)
        {
            return false;
        }
        let wet = in_water_or_bubble(world, mob);
        let land = || ai.sample_land_pos(mob, horizontal, vertical, None);
        let default = || ai.random_ground_position(mob, 10, 7, false);
        let target = if wet {
            land().or_else(default)
        } else if mob.combat_random_float().is_some_and(|p| p < 0.001) {
            default()
        } else {
            land()
        };
        let Some(at) = target else {
            return false;
        };
        self.destination = at;
        self.speed = speed;
        true
    }

    fn should_continue(&mut self, _: World<'_>, mob: Entity<'_>) -> bool {
        mob_ai::require().is_ok_and(|ai| ai.navigating(mob))
            && mobs::require().is_ok_and(|m| {
                m.passengers(mob).is_empty() && m.kind(mob).is_some_and(|kind| can_move(kind, mob))
            })
    }

    fn start(&mut self, _: World<'_>, mob: Entity<'_>) {
        if let Ok(ai) = mob_ai::require() {
            ai.walk_to(mob, self.destination, self.speed);
        }
    }

    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bottom_feeders_need_water_over_an_occluding_fluid_free_floor() {
        let start = Pos { x: 2, y: 13, z: -5 };
        let sample = |wet: bool, dry: bool, opaque: bool| {
            floor_cell(
                start,
                |p| p.y > 10,
                |p| wet && (4..=10).contains(&p.y),
                |_| dry,
                |_| opaque,
            )
        };
        assert_eq!(sample(true, true, true), Some([2.5, 3.5, -4.5]));
        assert_eq!(sample(false, true, true), None);
        assert_eq!(sample(true, false, true), None);
        assert_eq!(sample(true, true, false), None);
    }

    #[test]
    fn lobster_land_stroll_requires_known_empty_fluid() {
        let point = [-0.25, 150., 2.5];
        let check = |id: Option<&str>| {
            lobster_land_target(Some(point), |p| {
                assert_eq!((p.x, p.y, p.z), (-1, 150, 2));
                id.map(|s| s == "minecraft:empty")
            })
        };
        assert_eq!(check(Some("minecraft:empty")), Some(point));
        assert_eq!(check(Some("minecraft:water")), None);
        assert_eq!(check(Some("minecraft:lava")), None);
        assert_eq!(check(None), None);
        assert_eq!(lobster_land_target(None, |_| unreachable!()), None);
    }

    #[test]
    fn lobster_samples_all_columns_and_keeps_last_valid_floor() {
        let mut draws = 0;
        let target = feeding_target(
            Pos { x: -3, y: 27, z: 2 },
            |bound| {
                assert_eq!(bound, 5);
                draws += 1;
                Some(match draws {
                    1 | 2 => 0,
                    27 | 28 => 4,
                    _ => 2,
                })
            },
            |p| (p.x != -3).then(|| p.center()),
        );
        assert_eq!(draws, 30);
        assert_eq!(target, Some([-0.5, 30.5, 4.5]));
    }

    #[test]
    fn swimming_stops_at_the_first_blocked_water_cell() {
        let mut candidates = [8, 11].into_iter();
        let target = bottom_target(
            || candidates.next().map(|y| Pos { x: -1, y, z: 3 }),
            || Some(2),
            |p| {
                Some(Passage {
                    water: p.y <= 12,
                    pathfindable: (9..=12).contains(&p.y),
                })
            },
        );
        assert_eq!(target, Some([-0.5, 12.5, 3.5]));
    }

    #[test]
    fn dry_samples_are_bounded_and_a_missing_candidate_still_rolls() {
        let mut count = 0;
        let dry = |_| {
            Some(Passage {
                pathfindable: false,
                water: false,
            })
        };
        let target = bottom_target(
            || {
                count += 1;
                Some(Pos {
                    x: count,
                    y: 10,
                    z: 1,
                })
            },
            || Some(0),
            dry,
        );
        assert_eq!(target, Some([11.5, 11.5, 1.5]));
        let mut rolled = false;
        assert_eq!(
            bottom_target(
                || None,
                || {
                    rolled = true;
                    Some(0)
                },
                dry
            ),
            None
        );
        assert!(rolled);
    }
}
