//! Loaded Lanternfish formation and following from the 2.0.2 JoinSchoolGoal.
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{Content, World, WorldExtension},
    entities::{self, ENTITY_ALIVE, EntitiesExtension, Entity},
    mob_ai::{self, Goal, MobAiExtension, StatefulGoal, goal_control},
};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

const ID: &str = "alexscaves:lanternfish";
const MAX_SCHOOL: usize = 20;
const FOLLOW_RANGE_SQ: f64 = 121.0;
const LEASE: i64 = 40;
type Member = (&'static str, i32);

#[derive(Clone, Copy)]
struct Link {
    leader: i32,
    seen: i64,
}
type Links = HashMap<Member, Link>;
static LINKS: LazyLock<Mutex<Links>> = LazyLock::new(Mutex::default);

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    for extension in [
        WorldExtension::Dimension,
        WorldExtension::GameTime,
        WorldExtension::Random,
        WorldExtension::FluidId,
        WorldExtension::Survival,
        WorldExtension::DimensionMinimumY,
    ] {
        content.require_extension(extension)?;
    }
    entities::require()?.require_extension(EntitiesExtension::WaterContact)?;
    mob_ai::require()?.require_extension(MobAiExtension::Combat)?;
    mob_ai::require_stateful_goals()?;
    moddedmc_api::tags::require()?;
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    mob_ai::require().map_err(missing)?.configure_navigator(
        registry,
        ID,
        abi::MobNavigator::Swimming,
    )?;
    let goals = mob_ai::require_stateful_goals().map_err(missing)?;
    goals.add::<Baitball>(
        registry,
        &Goal {
            kind: ID,
            key: 0x090b_11c7_8d18_43eb,
            priority: 0,
            controls: goal_control::MOVE,
        },
    )?;
    goals.add::<SoloSwim>(
        registry,
        &Goal {
            kind: ID,
            key: 0x0f42_980c_fcba_3c0d,
            priority: 2,
            controls: goal_control::MOVE,
        },
    )?;
    goals.add::<School>(
        registry,
        &Goal {
            kind: ID,
            key: 0xe059_cfd4_1ddc_b344,
            priority: 1,
            controls: goal_control::MOVE,
        },
    )
}

fn current(now: i64, last: i64) -> bool {
    now >= last && now - last <= LEASE
}

fn size(links: &Links, dimension: &str, leader: i32) -> usize {
    1 + links
        .iter()
        .filter(|((world, _), link)| *world == dimension && link.leader == leader)
        .count()
}

fn recruit(links: &mut Links, dim: &'static str, id: i32, nearby: &[i32], now: i64) -> Option<i32> {
    links.retain(|_, link| current(now, link.seen));
    if let Some(link) = links.get_mut(&(dim, id)) {
        link.seen = now;
        return Some(link.leader);
    }
    if size(links, dim, id) > 1 {
        return None;
    }
    let leader = nearby
        .iter()
        .copied()
        .find(|&candidate| {
            if links.contains_key(&(dim, candidate)) {
                return false;
            }
            (2..MAX_SCHOOL).contains(&size(links, dim, candidate))
        })
        .unwrap_or(id);
    let mut remaining = MAX_SCHOOL.saturating_sub(size(links, dim, leader));
    for candidate in nearby.iter().copied().chain(std::iter::once(id)) {
        if remaining == 0 {
            break;
        }
        if candidate != leader
            && !links.contains_key(&(dim, candidate))
            && size(links, dim, candidate) == 1
        {
            links.insert((dim, candidate), Link { leader, seen: now });
            remaining -= 1;
        }
    }
    links.get(&(dim, id)).map(|link| link.leader)
}

fn wet_fish(mob: Entity<'_>) -> bool {
    mob.flags() & ENTITY_ALIVE != 0
        && mob.water_contact().is_some_and(|contact| contact.0)
        && crate::mob_catalog::logical_entity_id(mob) == ID
}

fn leader_position(world: World<'_>, mob: Entity<'_>, id: i32) -> Option<[f64; 3]> {
    let start = mob.view()?.position;
    entities::require()
        .ok()?
        .with_entity(world, id, |fish| {
            if !wet_fish(fish) {
                return None;
            }
            let at = fish.view()?.position;
            let distance_sq = at
                .into_iter()
                .zip(start)
                .map(|(x, y)| (x - y).powi(2))
                .sum::<f64>();
            (distance_sq <= FOLLOW_RANGE_SQ).then_some(at)
        })
        .flatten()
}

#[derive(Default)]
struct School {
    leader: Option<i32>,
    scan_after: Option<i64>,
    recalc: i64,
}

impl StatefulGoal for School {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Some(dim), Some(now), Some(view), Ok(entities)) = (
            world.dimension_id(),
            world.game_time(),
            mob.view(),
            entities::require(),
        ) else {
            return false;
        };
        if !wet_fish(mob) {
            return false;
        }
        let id = mob.id();
        let assigned = LINKS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&(dim, id))
            .filter(|link| current(now, link.seen))
            .copied();
        if let Some(link) = assigned {
            self.leader = Some(link.leader);
            return leader_position(world, mob, link.leader).is_some();
        }
        let due = self.scan_after.get_or_insert_with(|| {
            now.saturating_add(100 + i64::from(world.random_int(100).unwrap_or(0) % 20))
        });
        if now < *due {
            return false;
        }
        *due = now.saturating_add(100 + i64::from(world.random_int(100).unwrap_or(0) % 20));
        let at = view.position;
        let nearby = entities
            .entities_matching(
                world,
                at.map(|x| x - 8.0),
                at.map(|x| x + 8.0),
                id,
                moddedmc_api::abi::ENTITY_NON_LIVING | moddedmc_api::abi::ENTITY_IS_PLAYER,
            )
            .into_iter()
            .filter(|&other| entities.with_entity(world, other, wet_fish) == Some(true))
            .collect::<Vec<_>>();
        self.leader = recruit(
            &mut LINKS.lock().unwrap_or_else(PoisonError::into_inner),
            dim,
            id,
            &nearby,
            now,
        );
        self.leader.is_some()
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        wet_fish(mob)
            && self
                .leader
                .and_then(|id| leader_position(world, mob, id))
                .is_some()
    }

    fn start(&mut self, _: World<'_>, _: Entity<'_>) {
        self.recalc = i64::MIN;
    }

    fn stop(&mut self, world: World<'_>, mob: Entity<'_>) {
        let leader = self.leader.take();
        if let Some(dim) = world.dimension_id() {
            let is_orbiting = leader.is_some_and(|id| {
                CIRCLES
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .contains_key(&(dim, id))
            });
            if !is_orbiting || !wet_fish(mob) {
                LINKS
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(&(dim, mob.id()));
            }
        }
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(dim), Some(now), Some(leader)) =
            (world.dimension_id(), world.game_time(), self.leader)
        else {
            return;
        };
        if let Some(link) = LINKS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_mut(&(dim, mob.id()))
        {
            link.seen = now;
        }
        if now >= self.recalc {
            self.recalc = now.saturating_add(10);
            if let (Some(target), Ok(ai)) = (leader_position(world, mob, leader), mob_ai::require())
            {
                ai.walk_to(mob, target, 1.0);
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Circle {
    started: i64,
    duration: i64,
    center: Pos,
}
static CIRCLES: LazyLock<Mutex<HashMap<Member, Circle>>> = LazyLock::new(Mutex::default);

fn orbit(
    center: [f64; 3],
    tick: f64,
    duration: f64,
    radius: f64,
    speed: f64,
    clockwise: bool,
    age: f64,
) -> [f64; 3] {
    let progress = 1.0 - (tick / duration).clamp(0.0, 1.0);
    let angle = 10_f64.to_radians() * speed * if clockwise { -tick } else { tick };
    let radius = radius * progress + 1.75;
    [
        center[0] + radius * angle.cos(),
        (center[1] + (1.0 + 0.2 * (age + tick)).sin()).max(-62.0),
        center[2] + radius * progress * angle.sin(),
    ]
}

fn water(world: World<'_>, pos: Pos) -> bool {
    let Ok(tags) = moddedmc_api::tags::require() else {
        return false;
    };
    world
        .fluid_id(pos)
        .is_some_and(|id| tags.contains("fluid", "minecraft:water", &id))
}

fn column_y(current: i32, bottom: i32, top: i32, daylight: bool) -> Option<i32> {
    if bottom > top {
        return None;
    }
    let depth = (top - bottom) as f32;
    let (low, high) = if daylight {
        (bottom + (depth * 0.85) as i32, top)
    } else {
        (bottom + (depth * 0.25) as i32, top - (depth * 0.85) as i32)
    };
    // Minecraft's Mth.clamp returns the low bound first, even when the
    // release's two night bounds are inverted.
    Some(if current < low {
        low
    } else {
        current.min(high)
    })
}

fn local_center(world: World<'_>, start: Pos, span: i32) -> Option<Pos> {
    let min = world.min_y()?;
    let clock = world.day_time()?;
    let daylight = !clock.fixed_time && clock.ticks.rem_euclid(24_000) < 12_000;
    let sample = |start_y: i32, step: i32| {
        let mut p = Pos {
            y: start_y,
            ..start
        };
        // Bounded loaded-fluid scan at the release's five-cell stride.
        for _ in 0..128 {
            if p.y <= min || !water(world, p) {
                break;
            }
            p.y = p.y.saturating_add(step);
        }
        p.y.max(min)
    };
    let top = sample(start.y.saturating_add(1), 5);
    let bottom = sample(start.y.saturating_sub(1), -5);
    let center = Pos {
        y: column_y(start.y, bottom, top, daylight)?,
        ..start
    };
    for _ in 0..15 {
        let d = [
            world.random_int(span)?,
            world.random_int(span)?,
            world.random_int(span)?,
        ]
        .map(|x| x - span / 2);
        let p = Pos {
            x: center.x.saturating_add(d[0]),
            y: center.y.saturating_add(d[1]),
            z: center.z.saturating_add(d[2]),
        };
        if p.y > min.saturating_add(1) && water(world, p) {
            return Some(p);
        }
    }
    water(world, center).then_some(center)
}
#[derive(Default)]
struct Baitball {
    active: Option<(i32, Circle)>,
    next_circle: i64,
    radius: f64,
    speed: f64,
    clockwise: bool,
}

impl StatefulGoal for Baitball {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Some(dim), Some(now), Some(view)) =
            (world.dimension_id(), world.game_time(), mob.view())
        else {
            return false;
        };
        if !wet_fish(mob) {
            return false;
        }
        let id = mob.id();
        let (leader, leads) = {
            let links = LINKS.lock().unwrap_or_else(PoisonError::into_inner);
            let leader = links
                .get(&(dim, id))
                .filter(|link| current(now, link.seen))
                .map(|link| link.leader);
            let leads = links.iter().any(|(&(world, _), link)| {
                world == dim && link.leader == id && current(now, link.seen)
            });
            (leader, leads)
        };
        let leader = if leads {
            if now < self.next_circle {
                return false;
            }
            self.next_circle =
                now.saturating_add(100 + i64::from(world.random_int(150).unwrap_or(0)));
            let Some(center) = local_center(world, Pos::from_coords(view.position), 3) else {
                return false;
            };
            let circle = Circle {
                started: now,
                duration: 100 + i64::from(world.random_int(200).unwrap_or(0)),
                center,
            };
            let mut circles = CIRCLES.lock().unwrap_or_else(PoisonError::into_inner);
            circles.retain(|_, c| now >= c.started && now - c.started <= c.duration);
            circles.insert((dim, id), circle);
            id
        } else if let Some(leader) = leader {
            if leader_position(world, mob, leader).is_none() {
                return false;
            }
            leader
        } else {
            return false;
        };
        let Some(circle) = CIRCLES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&(dim, leader))
            .copied()
            .filter(|c| now >= c.started && now - c.started < c.duration)
        else {
            return false;
        };
        self.active = Some((leader, circle));
        self.radius =
            1.0 + 1.5 * f64::from(world.random_int(1 << 24).unwrap_or(0)) / f64::from(1 << 24);
        self.speed =
            0.75 + 0.5 * f64::from(world.random_int(1 << 24).unwrap_or(0)) / f64::from(1 << 24);
        self.clockwise = world.random_int(2) == Some(1);
        true
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Some((leader, circle)), Some(now)) = (self.active, world.game_time()) else {
            return false;
        };
        wet_fish(mob)
            && now >= circle.started
            && now - circle.started < circle.duration
            && (leader == mob.id() || leader_position(world, mob, leader).is_some())
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some((_, circle)), Some(dim), Some(now), Ok(ai)) = (
            self.active,
            world.dimension_id(),
            world.game_time(),
            mob_ai::require(),
        ) else {
            return;
        };
        if let Some(link) = LINKS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_mut(&(dim, mob.id()))
        {
            link.seen = now;
        }
        let aim = orbit(
            circle.center.center(),
            (now - circle.started) as f64,
            circle.duration as f64,
            self.radius,
            self.speed,
            self.clockwise,
            f64::from(mob.id()),
        );
        if water(world, Pos::from_coords(aim)) {
            ai.walk_to(mob, aim, self.speed);
        }
    }

    fn stop(&mut self, world: World<'_>, mob: Entity<'_>) {
        if let (Some((leader, _)), Some(dim)) = (self.active.take(), world.dimension_id())
            && leader == mob.id()
        {
            CIRCLES
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&(dim, leader));
        }
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
    }
}

// The release uses the same column chooser with a six-cell candidate
// cube for unaffiliated fish. Keep it below the school and baitball goals.
#[derive(Default)]
struct SoloSwim {
    target: Option<Pos>,
    until: i64,
}

impl StatefulGoal for SoloSwim {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Some(dim), Some(now), Some(view)) =
            (world.dimension_id(), world.game_time(), mob.view())
        else {
            return false;
        };
        if !wet_fish(mob) {
            return false;
        }
        {
            let links = LINKS.lock().unwrap_or_else(PoisonError::into_inner);
            if links.iter().any(|(&(key, id), link)| {
                key == dim && current(now, link.seen) && (id == mob.id() || link.leader == mob.id())
            }) {
                return false;
            }
        }
        self.target = local_center(world, Pos::from_coords(view.position), 6);
        self.target.is_some()
    }

    fn start(&mut self, world: World<'_>, mob: Entity<'_>) {
        if let (Some(now), Some(target), Ok(ai)) =
            (world.game_time(), self.target, mob_ai::require())
        {
            self.until = now.saturating_add(40);
            ai.walk_to(mob, target.center(), 1.0);
        }
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        wet_fish(mob)
            && world.game_time().is_some_and(|now| now < self.until)
            && mob_ai::require().is_ok_and(|ai| ai.navigating(mob))
    }

    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        self.target = None;
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn release_column_clamps_keep_day_night_bias() {
        assert_eq!(column_y(20, 0, 40, true), Some(34));
        assert_eq!(column_y(20, 0, 40, false), Some(6));
        assert_eq!(column_y(1, 0, 40, false), Some(10));
        assert_eq!(column_y(0, 1, 0, true), None);
    }

    #[test]
    fn release_orbit_shrinks_and_reverses_direction() {
        let center = [0.0, -80.0, 0.0];
        let start = orbit(center, 0.0, 120.0, 2.0, 1.0, false, 0.0);
        assert_eq!(start, [3.75, -62.0, 0.0]);
        let end = orbit(center, 120.0, 120.0, 2.0, 1.0, false, 0.0);
        assert_eq!(end[2], 0.0);
        let a = orbit(center, 10.0, 120.0, 2.0, 1.0, false, 0.0);
        let b = orbit(center, 10.0, 120.0, 2.0, 1.0, true, 0.0);
        assert_eq!(a[0], b[0]);
        assert_eq!(a[2], -b[2]);
    }

    #[test]
    fn cap_counts_leader_and_no_school_crosses_dimensions() {
        let mut links = Links::new();
        let near = (2..=30).collect::<Vec<_>>();
        assert_eq!(recruit(&mut links, "sea", 1, &near, 200), None);
        assert_eq!(size(&links, "sea", 1), 20);
        assert_eq!(recruit(&mut links, "sea", 2, &[1], 201), Some(1));
        assert_eq!(recruit(&mut links, "other", 2, &[1], 201), None);
        assert_eq!(size(&links, "other", 2), 2);
        assert_eq!(recruit(&mut links, "sea", 1, &[], 250), None);
        assert_eq!(size(&links, "sea", 1), 1);
    }
}
