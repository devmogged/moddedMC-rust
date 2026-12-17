//! Loaded Lanternfish formation and following from the 2.0.2 JoinSchoolGoal.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, abi,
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
    ] {
        content.require_extension(extension)?;
    }
    entities::require()?.require_extension(EntitiesExtension::WaterContact)?;
    mob_ai::require()?.require_extension(MobAiExtension::Combat)?;
    mob_ai::require_stateful_goals()?;
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    mob_ai::require().map_err(missing)?.configure_navigator(
        registry,
        ID,
        abi::MobNavigator::Swimming,
    )?;
    mob_ai::require_stateful_goals()
        .map_err(missing)?
        .add::<School>(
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
            .entities_in(world, at.map(|x| x - 8.0), at.map(|x| x + 8.0), -1)
            .into_iter()
            .filter(|&other| {
                other != id && entities.with_entity(world, other, wet_fish) == Some(true)
            })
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
        self.leader = None;
        if let Some(dim) = world.dimension_id() {
            LINKS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&(dim, mob.id()));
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

#[cfg(test)]
mod tests {
    use super::*;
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
