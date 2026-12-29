//! Gorilla and elephant caravans led by a silverback or adult tusked elephant.
use moddedmc_api::{
    content::World,
    entities::{self, Entity},
    mob_ai::{self, goal_phase},
    mobs,
};

pub const FOLLOW: u64 = 3012;
#[derive(Clone, Copy)]
struct Rules {
    kind: &'static str,
    head: &'static str,
    trail: &'static str,
    reset_speed: &'static str,
    radius: f64,
    join_distance: f64,
    gap: f64,
    start_speed: f64,
    resume_speed: f64,
}

const GORILLA: Rules = Rules {
    kind: "alexsmobs:gorilla",
    head: "alexsmobs:gorilla_caravan_head",
    trail: "alexsmobs:gorilla_caravan_trail",
    reset_speed: "alexsmobs:gorilla_caravan_reset_speed",
    radius: 15.,
    join_distance: 2.,
    gap: 2.,
    start_speed: 0.8,
    resume_speed: 1.5,
};
const ELEPHANT: Rules = Rules {
    kind: "alexsmobs:elephant",
    head: "alexsmobs:elephant_caravan_head",
    trail: "alexsmobs:elephant_caravan_trail",
    reset_speed: "alexsmobs:elephant_caravan_reset_speed",
    radius: 32.,
    join_distance: 5.,
    gap: 4.,
    start_speed: 0.5,
    resume_speed: 1.,
};
type Uuid = [u8; 16];

#[derive(Clone, Copy)]
struct Link {
    head: Uuid,
    speed_step: u8,
    grace: u8,
}

impl Link {
    fn load(mob: Entity<'_>, rules: Rules) -> Option<Self> {
        let bytes: [u8; 18] = mob.opaque_data(rules.head)?.try_into().ok()?;
        Some(Self {
            head: bytes[..16].try_into().ok()?,
            speed_step: bytes[16],
            grace: bytes[17],
        })
    }

    fn save(self, mob: Entity<'_>, rules: Rules) -> bool {
        let mut bytes = [0; 18];
        bytes[..16].copy_from_slice(&self.head);
        bytes[16] = self.speed_step;
        bytes[17] = self.grace;
        mob.set_opaque_data(rules.head, &bytes)
    }

    fn speed(self, rules: Rules) -> f64 {
        if self.speed_step < 5 {
            rules.start_speed * 1.2_f64.powi(i32::from(self.speed_step))
        } else {
            rules.resume_speed * 1.2_f64.powi(i32::from(self.speed_step - 5))
        }
    }

    fn continue_at(&mut self, distance: f64, rules: Rules) -> bool {
        if distance > 676. {
            if self.speed(rules) <= rules.resume_speed {
                self.speed_step += 1;
                self.grace = 40;
                return true;
            }
            if self.grace == 0 {
                return false;
            }
        }
        self.grace = self.grace.saturating_sub(1);
        true
    }
}

#[derive(Clone, Copy)]
struct Member {
    uuid: Uuid,
    position: [f64; 3],
    leader: bool,
    head: Option<Uuid>,
    trail: Option<Uuid>,
}

fn snapshot(mob: Entity<'_>, rules: Rules) -> Option<Member> {
    let mobs = mobs::require().ok()?;
    if mobs.kind(mob) != Some(rules.kind) || mobs.health(mob)?.0 <= 0. {
        return None;
    }
    Some(Member {
        uuid: mobs.uuid(mob)?,
        position: mob.view()?.position,
        leader: if rules.kind == ELEPHANT.kind {
            super::pack3::tusked(mob) && mobs.age(mob).is_some_and(|age| age >= 0)
        } else {
            super::pack3::silverback(mob)
        },
        head: Link::load(mob, rules).map(|link| link.head),
        trail: mob
            .opaque_data(rules.trail)
            .and_then(|bytes| bytes.try_into().ok()),
    })
}

fn with_member<R>(
    world: World<'_>,
    uuid: Uuid,
    rules: Rules,
    f: impl FnOnce(Entity<'_>) -> R,
) -> Option<R> {
    let mobs = mobs::require().ok()?;
    let entities = entities::require().ok()?;
    let id = mobs.by_uuid(world, &uuid)?;
    entities
        .with_entity(world, id, |mob| {
            (mobs.uuid(mob) == Some(uuid) && mobs.kind(mob) == Some(rules.kind)).then(|| f(mob))
        })
        .flatten()
}

fn get(world: World<'_>, uuid: Uuid, rules: Rules) -> Option<Member> {
    with_member(world, uuid, rules, |mob| snapshot(mob, rules)).flatten()
}

fn rooted(mut node: Member, mut depth: u8, mut get: impl FnMut(Uuid) -> Option<Member>) -> bool {
    while depth <= 8 {
        let Some(head) = node.head.and_then(&mut get) else {
            return false;
        };
        if head.trail != Some(node.uuid) {
            return false;
        }
        if head.leader {
            return true;
        }
        node = head;
        depth += 1;
    }
    false
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum()
}

fn follow_position(origin: [f64; 3], head: [f64; 3], gap: f64) -> [f64; 3] {
    let length = distance(origin, head).sqrt();
    let scale = if length > gap {
        (length - gap) / length
    } else {
        0.
    };
    std::array::from_fn(|i| origin[i] + (head[i] - origin[i]) * scale)
}

fn leave(world: World<'_>, mob: Entity<'_>, uuid: Uuid, rules: Rules) {
    if let Some(link) = Link::load(mob, rules) {
        with_member(world, link.head, rules, |head| {
            if head.opaque_data(rules.trail).as_deref() == Some(uuid.as_slice()) {
                head.set_opaque_data(rules.trail, &[]);
            }
        });
        mob.set_opaque_data(rules.head, &[]);
    }
}

fn choose(
    origin: [f64; 3],
    candidates: impl IntoIterator<Item = Member>,
    minimum: f64,
) -> Option<Member> {
    // A trailing member outranks even a nearer free leader.
    candidates
        .into_iter()
        .filter(|g| g.head.is_some() || g.leader)
        .min_by(|a, b| {
            a.head
                .is_none()
                .cmp(&b.head.is_none())
                .then_with(|| distance(origin, a.position).total_cmp(&distance(origin, b.position)))
        })
        .filter(|head| distance(origin, head.position) >= minimum)
}

fn caravan_candidates(
    min: [f64; 3],
    max: [f64; 3],
    radius: f64,
    requester: i32,
    query: impl FnOnce([f64; 3], [f64; 3], i32, u32) -> Vec<i32>,
) -> Vec<i32> {
    if !radius.is_finite()
        || radius < 0.0
        || (0..3).any(|i| !min[i].is_finite() || !max[i].is_finite() || min[i] > max[i])
    {
        return Vec::new();
    }
    let inflate = [radius, radius / 2., radius];
    let min = std::array::from_fn(|i| min[i] - inflate[i]);
    let max = std::array::from_fn(|i| max[i] + inflate[i]);
    if min.iter().chain(&max).any(|v| !v.is_finite()) {
        return Vec::new();
    }
    query(min, max, requester, moddedmc_api::abi::ENTITY_NON_LIVING)
}

pub fn goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let rules = match mobs::require().ok().and_then(|mobs| mobs.kind(mob)) {
        Some(kind) if kind == ELEPHANT.kind => ELEPHANT,
        Some(kind) if kind == GORILLA.kind => GORILLA,
        _ => return false,
    };
    let (Some(own), Ok(ai), Ok(entities)) =
        (snapshot(mob, rules), mob_ai::require(), entities::require())
    else {
        return false;
    };
    if phase == goal_phase::STOP {
        leave(world, mob, own.uuid, rules);
        mob.set_opaque_data(rules.reset_speed, &[1]);
        ai.stop(mob);
        return false;
    }
    if super::pack3::ordered_sit(mob)
        || (rules.kind == ELEPHANT.kind && super::pack3::caravan_blocked(mob))
    {
        return false;
    }
    if phase == goal_phase::CAN_START {
        if own.leader || (rules.kind == ELEPHANT.kind && super::pack3::tusked(mob)) {
            return false;
        }
        // Goals are recreated on load; discard any saved previous head before rejoining.
        leave(world, mob, own.uuid, rules);
        let Some(body) = mob.body() else { return false };
        let query = |min, max, except, exclude| {
            entities.entities_matching(world, min, max, except, exclude)
        };
        let candidates = caravan_candidates(body.min, body.max, rules.radius, mob.id(), query)
            .into_iter()
            .filter_map(|id| {
                entities
                    .with_entity(world, id, |mob| snapshot(mob, rules))
                    .flatten()
            })
            .filter(|g| {
                g.uuid != own.uuid
                    && g.trail
                        .and_then(|uuid| get(world, uuid, rules))
                        .is_none_or(|trail| trail.head != Some(g.uuid))
            });
        let Some(head) = choose(own.position, candidates, rules.join_distance) else {
            return false;
        };
        if !head.leader && !rooted(head, 1, |uuid| get(world, uuid, rules)) {
            return false;
        }
        let link = Link {
            head: head.uuid,
            speed_step: if mob.opaque_data(rules.reset_speed).as_deref() == Some(&[1]) {
                5
            } else {
                0
            },
            grace: 0,
        };
        if !link.save(mob, rules) {
            return false;
        }
        let joined = with_member(world, head.uuid, rules, |entity| {
            entity.set_opaque_data(rules.trail, &own.uuid)
        }) == Some(true);
        if !joined {
            mob.set_opaque_data(rules.head, &[]);
        }
        return joined;
    }
    let Some(mut link) = Link::load(mob, rules) else {
        return false;
    };
    let Some(head) = get(world, link.head, rules) else {
        return false;
    };
    if phase == goal_phase::CONTINUE {
        if !rooted(own, 0, |uuid| get(world, uuid, rules)) {
            return false;
        }
        let previous = (link.speed_step, link.grace);
        let keep = link.continue_at(distance(own.position, head.position), rules);
        if previous != (link.speed_step, link.grace) {
            link.save(mob, rules);
        }
        return keep;
    }
    if phase == goal_phase::TICK && mob.navigation_state().is_some_and(|state| state.done) {
        ai.walk_to(
            mob,
            follow_position(own.position, head.position, rules.gap),
            link.speed(rules),
        );
    }
    true
}

#[cfg(test)]
mod caravan_query_tests {
    use super::{ELEPHANT, GORILLA, caravan_candidates};

    #[test]
    fn caravan_query_preserves_both_species_body_ranges_and_candidate_order() {
        for (rules, expected_min, expected_max) in [
            (ELEPHANT, [-22.0, 4.0, -2.0], [46.0, 40.0, 66.0]),
            (GORILLA, [-5.0, 12.5, 15.0], [29.0, 31.5, 49.0]),
        ] {
            let ids = caravan_candidates(
                [10.0, 20.0, 30.0],
                [14.0, 24.0, 34.0],
                rules.radius,
                701,
                |min, max, except, exclude| {
                    assert_eq!(min, expected_min);
                    assert_eq!(max, expected_max);
                    assert_eq!(except, 701);
                    assert_eq!(exclude, moddedmc_api::abi::ENTITY_NON_LIVING);
                    (1..=300).collect()
                },
            );
            assert_eq!(ids, (1..=300).collect::<Vec<_>>());
        }
    }

    #[test]
    fn malformed_caravan_bounds_never_query() {
        for (min, max, radius) in [
            ([f64::NAN, 0.0, 0.0], [1.0; 3], 15.0),
            ([0.0; 3], [1.0, f64::INFINITY, 1.0], 32.0),
            ([0.0, 2.0, 0.0], [1.0; 3], 15.0),
            ([0.0; 3], [1.0; 3], f64::NAN),
            ([0.0; 3], [1.0; 3], -1.0),
            ([-f64::MAX; 3], [f64::MAX; 3], f64::MAX),
        ] {
            assert!(
                caravan_candidates(min, max, radius, 701, |_, _, _, _| {
                    panic!("invalid bounds must not query")
                })
                .is_empty()
            );
        }
    }
}
