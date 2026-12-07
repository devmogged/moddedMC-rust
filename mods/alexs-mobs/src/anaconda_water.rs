//! Water seeking and shore selection for the released semi-aquatic Anaconda.
use moddedmc_api::{
    Pos,
    content::World,
    entities::{self, Entity, EntityChange},
    mob_ai::{self, goal_phase},
    mobs,
};

pub(super) const FIND_WATER: u64 = 5026;
pub(super) const LEAVE_WATER: u64 = 5027;
const CLOCK: &str = "alexsmobs:anaconda_swim_clock";
const DESTINATION: &str = "alexsmobs:anaconda_water_destination";

fn water(world: World<'_>, pos: Pos) -> bool {
    world
        .fluid_id(pos)
        .is_some_and(|id| matches!(id.as_str(), "minecraft:water" | "minecraft:flowing_water"))
}

fn immersed(mob: Entity<'_>) -> bool {
    mob.water_contact().is_some_and(|(water, _, _)| water)
}

fn clock(mob: Entity<'_>, wet: bool) -> (i32, Option<[u8; 5]>) {
    let age = mob.age().unwrap_or_default();
    let recorded = mob.opaque_data(CLOCK).and_then(|bytes| {
        let [x, y, z, w, was_wet]: [u8; 5] = bytes.try_into().ok()?;
        (age > 1 && (was_wet != 0) == wet).then_some(i32::from_le_bytes([x, y, z, w]))
    });
    if let Some(since) = recorded {
        return (age.saturating_sub(since), None);
    }
    let since = if age <= 1 && !wet { -1000 } else { age };
    let [x, y, z, w] = since.to_le_bytes();
    (age.saturating_sub(since), Some([x, y, z, w, u8::from(wet)]))
}

pub(super) fn tick(mob: Entity<'_>) {
    if let Some(update) = clock(mob, immersed(mob)).1 {
        mob.set_opaque_data(CLOCK, &update);
    }
}

fn should_leave(world: World<'_>, mob: Entity<'_>, target: Option<i32>) -> bool {
    if mobs::require().is_ok_and(|mobs| !mobs.passengers(mob).is_empty()) {
        return false;
    }
    if let (Some(id), Ok(entities)) = (target, entities::require())
        && entities.with_entity(world, id, |prey| !immersed(prey)) == Some(true)
    {
        return true;
    }
    let wet = immersed(mob);
    super::anaconda_digestion::shedding(mob) || (wet && clock(mob, wet).0 > 600)
}

fn find_water(world: World<'_>, origin: Pos) -> Option<Pos> {
    let mut selected = None;
    for _ in 0..15 {
        let mut p = Pos {
            x: origin.x + super::random(12) as i32 - 6,
            y: origin.y + 3,
            z: origin.z + super::random(12) as i32 - 6,
        };
        while p.y > 1
            && super::pack5::block_at(world, p).is_some_and(|block| {
                matches!(
                    block.as_str(),
                    "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
                )
            })
        {
            p.y -= 1;
        }
        if water(world, p) {
            selected = Some(p);
        }
    }
    selected
}

fn land(world: World<'_>, mob: Entity<'_>, ai: mob_ai::MobAi) -> Option<Pos> {
    for _ in 0..8 {
        let at = ai.sample_land_pos(mob, 23, 7, None)?;
        let [x, y, z] = at.map(|axis| axis.floor() as i32);
        if !(x - 2..=x + 2).any(|bx| {
            (z - 2..=z + 2).any(|bz| {
                water(world, Pos { x: bx, y, z: bz })
                    || water(
                        world,
                        Pos {
                            x: bx,
                            y: y - 1,
                            z: bz,
                        },
                    )
            })
        }) {
            return Some(Pos { x, y, z });
        }
    }
    None
}

pub(super) fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Some(view)) = (mob_ai::require(), mob.view()) else {
        return false;
    };
    let [x, y, z] = view.position.map(|axis| axis.floor() as i32);
    let position = Pos { x, y, z };
    let wet = water(world, position);
    let target = ai.target(mob);
    let leaving = key == LEAVE_WATER;
    let eligible = || {
        let leave = should_leave(world, mob, target);
        if leaving {
            leave
        } else {
            target.is_none() && !leave && !immersed(mob) && clock(mob, false).0 >= 1000
        }
    };
    if phase == goal_phase::CAN_START {
        if (leaving && !wet)
            || (!leaving && (wet || !view.on_ground))
            || (target.is_none() && super::random(30) != 0)
            || !eligible()
        {
            return false;
        }
        let selected = if leaving {
            land(world, mob, ai)
        } else {
            find_water(world, position)
        };
        return selected.is_some_and(|p| {
            let bytes = [p.x, p.y, p.z].map(i32::to_le_bytes);
            mob.set_opaque_data(DESTINATION, bytes.as_flattened())
        });
    }
    if phase == goal_phase::STOP {
        mob.set_opaque_data(DESTINATION, &[]);
        return false;
    }
    let Some(bytes) = mob
        .opaque_data(DESTINATION)
        .and_then(|bytes| <[u8; 12]>::try_from(bytes).ok())
    else {
        return false;
    };
    let [x, y, z] = std::array::from_fn(|axis| {
        i32::from_le_bytes(std::array::from_fn(|i| bytes[axis * 4 + i]))
    });
    match phase {
        goal_phase::CONTINUE => {
            if !eligible() {
                ai.stop(mob);
                return false;
            }
            ai.navigating(mob)
                && if leaving {
                    !water(world, Pos { x, y, z })
                } else {
                    !wet
                }
        }
        goal_phase::START | goal_phase::TICK => {
            ai.walk_to(mob, [x, y, z].map(f64::from), 1.);
            if leaving
                && phase == goal_phase::TICK
                && immersed(mob)
                && mob.horizontal_collision() == Some(true)
            {
                let (sin, cos) = f64::from(view.yaw).to_radians().sin_cos();
                mob.change(&EntityChange {
                    mask: entities::SET_MOTION,
                    motion: [
                        view.motion[0] - sin * 0.2,
                        view.motion[1] + 0.1,
                        view.motion[2] + cos * 0.2,
                    ],
                    ..Default::default()
                });
            }
            false
        }
        _ => false,
    }
}
