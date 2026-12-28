//! Stegonaut's persisted ground-pack leadership and following.
use super::{distance, stegonaut};
use crate::{ENTITIES, MOB_AI, MOBS, cindervane_wild, eggs, family, taming};
use moddedmc_api::{
    content::World,
    entities::{ENTITY_ALIVE, Entity},
    mob_ai::goal_phase,
    tick_count,
};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

const LINK: &str = "saintsdragons:pack";
const RADIUS: f64 = 48.0;
const MAX_FOLLOWERS: usize = 3;
type Uuid = [u8; 16];

pub(super) fn leader(mob: Entity<'_>) -> Option<Uuid> {
    cindervane_wild::link(mob, LINK)
}

pub(super) fn clear_tame_link(mob: Entity<'_>) {
    if taming::is_tamed(mob) {
        cindervane_wild::save_link(mob, LINK, None);
    }
}

pub(super) fn participates(mob: Entity<'_>) -> bool {
    stegonaut(mob)
        && !taming::is_tamed(mob)
        && !eggs::is_juvenile(mob)
        && mob.flags() & ENTITY_ALIVE != 0
        && crate::roost::sleep_clip(mob.id()).is_none()
}

#[derive(Clone, Copy)]
struct Member {
    id: i32,
    uuid: Uuid,
    health: f32,
    female: bool,
}

fn member(mob: Entity<'_>) -> Option<Member> {
    if !participates(mob) {
        return None;
    }
    let mobs = MOBS.get()?;
    let (health, max) = mobs.health(mob)?;
    Some(Member {
        id: mob.id(),
        uuid: mobs.uuid(mob)?,
        health: health / max.max(1.0),
        female: crate::appearance::Appearance::is_female(mob),
    })
}

fn better(candidate: Member, current: Member) -> bool {
    let rank = |m: Member| (m.health * 100.0).round() as i32;
    rank(candidate) > rank(current)
        || (rank(candidate) == rank(current)
            && if (candidate.health - current.health).abs() > 0.0001 {
                candidate.health > current.health
            } else {
                candidate.uuid < current.uuid
            })
}

fn has_capacity(followers: usize, already_assigned: bool) -> bool {
    if already_assigned {
        followers <= MAX_FOLLOWERS
    } else {
        followers < MAX_FOLLOWERS
    }
}

// Ground pack capacity counts every linked follower around the candidate.
// Invalid geometry must not masquerade as an empty, available pack.
fn capacity_from_query(
    bounds: Option<([f64; 3], [f64; 3])>,
    candidate_id: i32,
    already_assigned: bool,
    query: impl FnOnce([f64; 3], [f64; 3], i32, u32) -> Vec<i32>,
    mut linked: impl FnMut(i32) -> bool,
) -> bool {
    let Some((min, max)) = bounds else {
        return false;
    };
    if min.into_iter().zip(max).any(|(lo, hi)| {
        !lo.is_finite()
            || !hi.is_finite()
            || lo > hi
            || !(lo - RADIUS).is_finite()
            || !(hi + RADIUS).is_finite()
    }) {
        return false;
    }
    let followers = super::nearby_candidates(min, max, RADIUS, candidate_id, query)
        .into_iter()
        .filter(|&id| linked(id))
        .count();
    has_capacity(followers, already_assigned)
}

fn capacity(world: World<'_>, candidate: Entity<'_>, uuid: Uuid, stored: Option<Uuid>) -> bool {
    let Some(entities) = ENTITIES.get() else {
        return false;
    };
    capacity_from_query(
        candidate.body().map(|body| (body.min, body.max)),
        candidate.id(),
        stored == Some(uuid),
        |min, max, except, exclude| entities.entities_matching(world, min, max, except, exclude),
        |id| {
            entities.with_entity(world, id, |other| {
                stegonaut(other) && leader(other) == Some(uuid)
            }) == Some(true)
        },
    )
}

// Ground-pack fallback considers the member's entire body, not a capped page.
fn leader_candidates(
    bounds: Option<([f64; 3], [f64; 3])>,
    member_id: i32,
    query: impl FnOnce([f64; 3], [f64; 3], i32, u32) -> Vec<i32>,
) -> Vec<i32> {
    let Some((min, max)) = bounds else {
        return Vec::new();
    };
    if min.into_iter().zip(max).any(|(lo, hi)| {
        !lo.is_finite()
            || !hi.is_finite()
            || lo > hi
            || !(lo - RADIUS).is_finite()
            || !(hi + RADIUS).is_finite()
    }) {
        return Vec::new();
    }
    super::nearby_candidates(min, max, RADIUS, member_id, query)
}

fn resolve(world: World<'_>, mob: Entity<'_>, me: Member) -> Option<Uuid> {
    let (Some(mobs), Some(entities)) = (MOBS.get(), ENTITIES.get()) else {
        return None;
    };
    let stored = leader(mob);
    let eligible = |id| {
        entities
            .with_entity(world, id, |candidate| {
                let m = member(candidate)?;
                (!m.female && m.id != me.id && capacity(world, candidate, m.uuid, stored))
                    .then_some(m)
            })
            .flatten()
    };
    let selected = stored
        .and_then(|uuid| mobs.by_uuid(world, &uuid))
        .and_then(eligible)
        .or_else(|| {
            let mut best = (!me.female).then_some(me);
            let candidates = leader_candidates(
                mob.body().map(|body| (body.min, body.max)),
                mob.id(),
                |min, max, except, exclude| {
                    entities.entities_matching(world, min, max, except, exclude)
                },
            );
            for candidate in candidates.into_iter().filter_map(eligible) {
                if best.is_none_or(|current| better(candidate, current)) {
                    best = Some(candidate);
                }
            }
            best.filter(|m| m.id != me.id)
        });
    cindervane_wild::save_link(mob, LINK, Some(selected.map_or(me.uuid, |m| m.uuid)));
    selected.map(|m| m.uuid)
}

#[derive(Clone, Copy)]
struct Refresh {
    next: u64,
    leader: Option<Uuid>,
}
static REFRESH: LazyLock<Mutex<HashMap<Uuid, Refresh>>> = LazyLock::new(Mutex::default);

fn pace(distance: f64) -> f64 {
    if distance > 10.0 { 1.1 } else { 0.7 }
}

// Ground following must consider every assigned live baby in the member's
// own expanded body; a capped first page can hide an eligible baby.
fn has_assigned_baby(
    bounds: Option<([f64; 3], [f64; 3])>,
    member_id: i32,
    query: impl FnOnce([f64; 3], [f64; 3], i32, u32) -> Vec<i32>,
    assigned: impl FnMut(i32) -> bool,
) -> bool {
    let Some((min, max)) = bounds else {
        return false;
    };
    let radius = 16.0;
    if min.into_iter().zip(max).any(|(lo, hi)| {
        !lo.is_finite()
            || !hi.is_finite()
            || lo > hi
            || !(lo - radius).is_finite()
            || !(hi + radius).is_finite()
    }) {
        return false;
    }
    super::nearby_candidates(min, max, radius, member_id, query)
        .into_iter()
        .any(assigned)
}

pub(crate) fn follow(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(ai), Some(mobs), Some(entities), Some(view)) =
        (MOB_AI.get(), MOBS.get(), ENTITIES.get(), mob.view())
    else {
        return false;
    };
    if phase == goal_phase::STOP {
        ai.stop(mob);
        return false;
    }
    let Some(me) = member(mob) else {
        cindervane_wild::save_link(mob, LINK, None);
        return false;
    };
    if ai.target(mob).is_some()
        || !mobs.passengers(mob).is_empty()
        || mob.vehicle().is_some()
        || crate::breed::in_love(mob)
        || mob.water_contact().is_some_and(|(water, _, _)| water)
        || has_assigned_baby(
            mob.body().map(|body| (body.min, body.max)),
            mob.id(),
            |min, max, except, exclude| {
                entities.entities_matching(world, min, max, except, exclude)
            },
            |id| {
                entities.with_entity(world, id, |baby| {
                    stegonaut(baby)
                        && eggs::is_juvenile(baby)
                        && baby.flags() & ENTITY_ALIVE != 0
                        && family::assigned_parent(baby) == Some(me.uuid)
                }) == Some(true)
            },
        )
    {
        return false;
    }

    let now = tick_count();
    let cached = REFRESH
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&me.uuid)
        .copied();
    let selected = if let Some(cached) = cached.filter(|r| now < r.next) {
        cached.leader
    } else {
        let selected = resolve(world, mob, me);
        let mut refresh = REFRESH.lock().unwrap_or_else(PoisonError::into_inner);
        refresh.retain(|_, r| r.next.saturating_add(200) > now);
        refresh.insert(
            me.uuid,
            Refresh {
                next: now + 60 + crate::ai::random(11),
                leader: selected,
            },
        );
        selected
    };
    let Some(at) = selected
        .and_then(|uuid| mobs.by_uuid(world, &uuid))
        .and_then(|id| {
            entities
                .with_entity(world, id, |other| {
                    member(other).filter(|m| !m.female)?;
                    other.view().map(|v| v.position)
                })
                .flatten()
        })
    else {
        return false;
    };
    let d = distance(view.position, at);
    match phase {
        goal_phase::CAN_START => d > 16.0,
        goal_phase::CONTINUE => d > 8.0,
        goal_phase::START | goal_phase::TICK => {
            ai.look_at(mob, at);
            if d <= 8.0 {
                ai.stop(mob);
            } else if phase == goal_phase::START || now.is_multiple_of(8) || !ai.navigating(mob) {
                ai.walk_to(mob, at, pace(d));
            }
            false
        }
        _ => false,
    }
}

#[cfg(test)]
mod capacity_tests {
    use super::capacity_from_query;

    #[test]
    fn complete_candidate_census_counts_late_linked_followers() {
        let ids: Vec<_> = (1000..1300).collect();
        let bounds = Some(([47.5, 80.0, -0.5], [48.5, 83.0, 0.5]));
        for (first_linked, assigned, expected) in [
            (1298, false, true),
            (1297, false, false),
            (1297, true, true),
            (1296, true, false),
        ] {
            assert_eq!(
                capacity_from_query(
                    bounds,
                    42,
                    assigned,
                    |min, max, except, exclude| {
                        assert_eq!(min, [-0.5, 32.0, -48.5]);
                        assert_eq!(max, [96.5, 131.0, 48.5]);
                        assert_eq!(except, 42);
                        assert_eq!(
                            exclude,
                            moddedmc_api::abi::ENTITY_NON_LIVING
                                | moddedmc_api::abi::ENTITY_IS_PLAYER
                        );
                        ids.clone()
                    },
                    |id| id >= first_linked,
                ),
                expected
            );
        }
    }

    #[test]
    fn unavailable_or_malformed_candidate_body_refuses_capacity_without_query() {
        for bounds in [
            None,
            Some(([0.0, f64::NAN, 0.0], [1.0; 3])),
            Some(([0.0; 3], [1.0, f64::INFINITY, 1.0])),
            Some(([0.0, 0.0, f64::NEG_INFINITY], [1.0; 3])),
            Some(([2.0, 0.0, 0.0], [1.0; 3])),
        ] {
            for assigned in [false, true] {
                assert!(!capacity_from_query(
                    bounds,
                    42,
                    assigned,
                    |_, _, _, _| panic!("no usable candidate body"),
                    |_| panic!("no candidate query"),
                ));
            }
        }
    }
}

#[cfg(test)]
mod leader_candidate_tests {
    use super::leader_candidates;

    #[test]
    fn fallback_preserves_every_candidate_and_query_order() {
        let ids: Vec<_> = (1000..1300).rev().collect();
        let result = leader_candidates(
            Some(([47.5, 80.0, -0.5], [48.5, 83.0, 0.5])),
            42,
            |min, max, except, exclude| {
                assert_eq!(min, [-0.5, 32.0, -48.5]);
                assert_eq!(max, [96.5, 131.0, 48.5]);
                assert_eq!(except, 42);
                assert_eq!(
                    exclude,
                    moddedmc_api::abi::ENTITY_NON_LIVING | moddedmc_api::abi::ENTITY_IS_PLAYER
                );
                ids.clone()
            },
        );
        assert_eq!(result.len(), 300);
        assert_eq!(result.last(), Some(&1000));
        assert_eq!(result, ids);
    }

    #[test]
    fn malformed_member_body_has_no_fallback_candidates_or_query() {
        for bounds in [
            None,
            Some(([0.0, f64::NAN, 0.0], [1.0; 3])),
            Some(([0.0; 3], [1.0, f64::INFINITY, 1.0])),
            Some(([0.0, 0.0, f64::NEG_INFINITY], [1.0; 3])),
            Some(([2.0, 0.0, 0.0], [1.0; 3])),
        ] {
            let candidates = leader_candidates(bounds, 42, |_, _, _, _| panic!("invalid bounds"));
            assert!(candidates.is_empty());
        }
    }
}

#[cfg(test)]
mod assigned_baby_tests {
    use super::has_assigned_baby;

    #[test]
    fn complete_body_finds_a_late_assigned_baby_and_checks_nonmatches() {
        let ids: Vec<_> = (1000..1300).collect();
        let bounds = Some(([15.5, 80.0, -0.5], [16.5, 83.0, 0.5]));
        for expected in [false, true] {
            let mut inspected = 0;
            let actual = has_assigned_baby(
                bounds,
                42,
                |min, max, except, exclude| {
                    assert_eq!(min, [-0.5, 64.0, -16.5]);
                    assert_eq!(max, [32.5, 99.0, 16.5]);
                    assert_eq!(except, 42);
                    assert_eq!(
                        exclude,
                        moddedmc_api::abi::ENTITY_NON_LIVING | moddedmc_api::abi::ENTITY_IS_PLAYER
                    );
                    ids.clone()
                },
                |id| {
                    inspected += 1;
                    expected && id == 1299
                },
            );
            assert_eq!(actual, expected);
            assert_eq!(inspected, 300);
        }
    }

    #[test]
    fn invalid_or_missing_body_has_no_baby_query() {
        for bounds in [
            None,
            Some(([0.0, f64::NAN, 0.0], [1.0; 3])),
            Some(([0.0; 3], [1.0, f64::INFINITY, 1.0])),
            Some(([0.0, 0.0, f64::NEG_INFINITY], [1.0; 3])),
            Some(([2.0, 0.0, 0.0], [1.0; 3])),
        ] {
            assert!(!has_assigned_baby(
                bounds,
                42,
                |_, _, _, _| panic!("invalid body"),
                |_| panic!("no entity query"),
            ));
        }
    }
}
