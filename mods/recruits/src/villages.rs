//! Loaded village conversions from VillagerEvents and VillagerBecomeNobleGoal.
use std::{
    collections::{BTreeSet, HashMap},
    sync::{Mutex, OnceLock},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable,
    content::World,
    entities::{ENTITY_ALIVE, Entity, EntityBody},
    mobs::{self, VillagerReputation},
    tick_count,
};

use crate::{
    ENTITIES, MOBS, config,
    model::{Class, Order, Recruit, stack},
    units,
};

type Nbt = HashMap<String, Value>;
type NobleTimers = HashMap<(usize, [u8; 16]), (u64, u64)>;
static NOBLE_TIMERS: Mutex<Option<NobleTimers>> = Mutex::new(None);
const SCAN_INTERVAL: u64 = 20;
static REPUTATION: OnceLock<VillagerReputation> = OnceLock::new();

pub(crate) fn initialize() -> Result<(), InterfaceUnavailable> {
    let _ = REPUTATION.set(mobs::require_villager_reputation()?);
    Ok(())
}

fn defense_bounds(at: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    (
        [at[0] - 30., at[1] - 8., at[2] - 30.],
        [at[0] + 30., at[1] + 8., at[2] + 30.],
    )
}

pub(crate) fn hostile_player(world: World<'_>, at: [f64; 3], player: Entity<'_>) -> bool {
    let (Some(entities), Some(mobs), Some(reputation), Some(view)) =
        (ENTITIES.get(), MOBS.get(), REPUTATION.get(), player.view())
    else {
        return false;
    };
    let (min, max) = defense_bounds(at);
    if !matches!(mobs.game_mode(player), Some(0 | 2))
        || player.is_attackable() == Some(false)
        || !view
            .position
            .iter()
            .enumerate()
            .all(|(i, value)| *value >= min[i] && *value <= max[i])
    {
        return false;
    }
    entities
        .entities_matching(
            world,
            min,
            max,
            player.id(),
            moddedmc_api::entities::ENTITY_HANGING
                | moddedmc_api::entities::ENTITY_PUSH_IGNORED
                | moddedmc_api::abi::ENTITY_NON_LIVING
                | moddedmc_api::abi::ENTITY_IS_PLAYER,
        )
        .into_iter()
        .any(|id| {
            entities
                .with_entity(world, id, |villager| {
                    units::is_villager_type(villager.type_id())
                        && mobs.kind(villager).is_none()
                        && villager.flags() & ENTITY_ALIVE != 0
                        && reputation
                            .reputation(villager, player)
                            .is_some_and(|value| value <= -100)
                })
                .unwrap_or(false)
        })
}

fn noble_candidate(snapshot: &[u8]) -> bool {
    units::is_adult_villager(snapshot)
        && fastnbt::from_bytes::<Nbt>(snapshot).is_ok_and(|fields| {
            matches!(
                fields.get("VillagerData"),
                Some(Value::Compound(data))
                    if matches!(data.get("profession"), Some(Value::String(profession)) if profession == "minecraft:none" || profession == "none")
            )
        })
}

fn natural_golem(snapshot: &[u8]) -> bool {
    // The host explicitly saves PlayerCreated. Do not guess when it is absent.
    fastnbt::from_bytes::<Nbt>(snapshot)
        .is_ok_and(|fields| matches!(fields.get("PlayerCreated"), Some(Value::Byte(0))))
}

fn noble_delay(uuid: [u8; 16]) -> u64 {
    1200 + u64::from_le_bytes(uuid[..8].try_into().unwrap_or_default()) % 600
}

fn due(timers: &mut NobleTimers, world: usize, uuid: [u8; 16], now: u64) -> bool {
    let timer = timers.entry((world, uuid)).or_insert((now, now));
    if now.saturating_sub(timer.1) > SCAN_INTERVAL || now < timer.1 {
        *timer = (now, now);
    }
    timer.1 = now;
    if now.saturating_sub(timer.0) < noble_delay(uuid) {
        return false;
    }
    timer.0 = now;
    true
}

fn defender_class(roll: u8) -> Class {
    match roll % 6 {
        0 => Class::Shieldman,
        1 => Class::Bowman,
        2 => Class::Crossbowman,
        _ => Class::Recruit,
    }
}

/// The source village conversions inflate the actual candidate AABB, not
/// its feet position. A point-centered census can omit an existing actor
/// just inside the expanded upper or side face.
fn inflated_body(body: Option<EntityBody>, radius: f64) -> Option<([f64; 3], [f64; 3])> {
    let body = body?;
    if body
        .min
        .iter()
        .zip(&body.max)
        .any(|(min, max)| !min.is_finite() || !max.is_finite() || min > max)
    {
        return None;
    }
    Some((body.min.map(|n| n - radius), body.max.map(|n| n + radius)))
}

fn noble_neighborhood_allows(
    body: Option<EntityBody>,
    census: impl FnOnce([f64; 3], [f64; 3]) -> (usize, usize, usize),
) -> bool {
    let Some((min, max)) = inflated_body(body, 100.) else {
        return false;
    };
    let (villagers, nobles, _) = census(min, max);
    villagers >= 7 && nobles == 0
}

fn golem_neighborhood_count(
    body: Option<EntityBody>,
    census: impl FnOnce([f64; 3], [f64; 3]) -> (usize, usize, usize),
) -> Option<usize> {
    let (min, max) = inflated_body(body, 32.)?;
    Some(census(min, max).2)
}

fn current_body(world: World<'_>, id: i32, uuid: [u8; 16]) -> Option<EntityBody> {
    let (entities, mobs) = (ENTITIES.get()?, MOBS.get()?);
    entities
        .with_entity(world, id, |mob| {
            if mobs.uuid(mob) != Some(uuid) {
                return None;
            }
            mob.body()
        })
        .flatten()
}

fn current_noble_neighborhood_allows(world: World<'_>, id: i32, uuid: [u8; 16]) -> bool {
    noble_neighborhood_allows(current_body(world, id, uuid), |min, max| {
        counts(world, min, max)
    })
}

fn current_golem_neighborhood_count(world: World<'_>, id: i32, uuid: [u8; 16]) -> Option<usize> {
    golem_neighborhood_count(current_body(world, id, uuid), |min, max| {
        counts(world, min, max)
    })
}

fn counts(world: World<'_>, min: [f64; 3], max: [f64; 3]) -> (usize, usize, usize) {
    let (Some(entities), Some(mobs)) = (ENTITIES.get(), MOBS.get()) else {
        return (0, 0, 0);
    };
    let mut count = (0, 0, 0);
    for id in entities.entities_matching(
        world,
        min,
        max,
        -1,
        moddedmc_api::entities::ENTITY_HANGING
            | moddedmc_api::entities::ENTITY_PUSH_IGNORED
            | moddedmc_api::abi::ENTITY_NON_LIVING
            | moddedmc_api::abi::ENTITY_IS_PLAYER,
    ) {
        let _ = entities.with_entity(world, id, |mob| {
            if mob.flags() & ENTITY_ALIVE == 0 {
                return;
            }
            match mobs.kind(mob).and_then(Class::from_id) {
                Some(Class::Noble) => count.1 += 1,
                Some(_) => count.2 += 1,
                None if units::is_villager_type(mob.type_id()) && mobs.kind(mob).is_none() => {
                    count.0 += 1
                }
                None => {}
            }
        });
    }
    count
}

pub(crate) fn tick(world: World<'_>) {
    let now = tick_count();
    if !now.is_multiple_of(SCAN_INTERVAL) || (!config::noble_spawns() && !config::golem_override())
    {
        return;
    }
    let (Some(entities), Some(mobs)) = (ENTITIES.get(), MOBS.get()) else {
        return;
    };
    let mut ids = BTreeSet::new();
    for player in entities.players(world) {
        if let Some(at) = entities
            .with_entity(world, player, |p| p.view().map(|v| v.position))
            .flatten()
        {
            ids.extend(entities.entities_matching(
                world,
                at.map(|n| n - 128.),
                at.map(|n| n + 128.),
                -1,
                moddedmc_api::entities::ENTITY_HANGING
                    | moddedmc_api::entities::ENTITY_PUSH_IGNORED
                    | moddedmc_api::abi::ENTITY_NON_LIVING
                    | moddedmc_api::abi::ENTITY_IS_PLAYER,
            ));
        }
    }
    for id in ids {
        let Some((uuid, at, snapshot, villager)) = entities
            .with_entity(world, id, |mob| {
                let villager = units::is_villager_type(mob.type_id());
                if villager {
                    if !config::noble_spawns()
                        || mobs.mob_sleeping(mob) == Some(true)
                        || crate::patrols::caravan_member(mob)
                    {
                        return None;
                    }
                } else if !config::golem_override()
                    || !matches!(mob.type_id(), "minecraft:iron_golem" | "iron_golem")
                {
                    return None;
                }
                let snapshot = units::natural_snapshot(mob)?;
                if (villager && !noble_candidate(&snapshot))
                    || (!villager && !natural_golem(&snapshot))
                {
                    return None;
                }
                Some((mobs.uuid(mob)?, mob.view()?.position, snapshot, villager))
            })
            .flatten()
        else {
            continue;
        };
        if villager {
            let ready = {
                let Ok(mut timers) = NOBLE_TIMERS.lock() else {
                    continue;
                };
                due(
                    timers.get_or_insert_with(HashMap::new),
                    world.id(),
                    uuid,
                    now,
                )
            };
            if ready && current_noble_neighborhood_allows(world, id, uuid) {
                let state = Recruit::new_in_world(Class::Noble, at, world);
                let _ = units::spawn_natural_replacement(world, id, uuid, state, snapshot, true);
            }
        } else {
            let Some(recruits) = current_golem_neighborhood_count(world, id, uuid) else {
                continue;
            };
            if recruits >= config::max_village_recruits() {
                let _ = entities.with_entity(world, id, |mob| {
                    if mobs.uuid(mob) == Some(uuid)
                        && units::natural_snapshot(mob).is_some_and(|data| natural_golem(&data))
                    {
                        let _ = mob.discard();
                    }
                });
            } else {
                let mut state = Recruit::new_in_world(defender_class(uuid[0]), at, world);
                state.village_guard = true;
                state.order = Order::HoldHere;
                if let Some(bread) = stack("minecraft:bread") {
                    state.stock_food(bread, 1);
                }
                let _ = units::spawn_natural_replacement(world, id, uuid, state, snapshot, false);
            }
        }
    }
    if let Ok(mut timers) = NOBLE_TIMERS.lock()
        && let Some(timers) = timers.as_mut()
    {
        timers.retain(|_, (_, last)| now.saturating_sub(*last) <= SCAN_INTERVAL);
    }
}

#[cfg(test)]
mod tests {
    use super::{EntityBody, golem_neighborhood_count, noble_neighborhood_allows};

    #[test]
    fn noble_census_inflates_the_candidate_body_not_its_feet() {
        let body = EntityBody {
            min: [-0.25, 64., 9.75],
            max: [0.25, 65.75, 10.25],
            ..Default::default()
        };
        let assert_bounds = |min, max| {
            assert_eq!(min, [-100.25, -36., -90.25]);
            assert_eq!(max, [100.25, 165.75, 110.25]);
        };
        // The other noble intersects the expanded upper face but not the
        // previous feet-centered census (whose upper face was at y=164).
        let existing_noble = EntityBody {
            min: [-0.25, 164.5, 9.75],
            max: [0.25, 166.25, 10.25],
            ..Default::default()
        };
        assert!(!noble_neighborhood_allows(Some(body), |min, max| {
            assert_bounds(min, max);
            let overlaps = (0..3).all(|axis| {
                existing_noble.min[axis] < max[axis] && existing_noble.max[axis] > min[axis]
            });
            assert!(overlaps);
            (7, usize::from(overlaps), 0)
        }));
        assert!(noble_neighborhood_allows(Some(body), |min, max| {
            assert_bounds(min, max);
            (7, 0, 0)
        }));
        assert!(!noble_neighborhood_allows(Some(body), |min, max| {
            assert_bounds(min, max);
            (6, 0, 0)
        }));
    }

    #[test]
    fn noble_census_does_not_query_without_a_valid_body() {
        let never_query = |_, _| panic!("missing or invalid candidate body must not query");
        assert!(!noble_neighborhood_allows(None, never_query));
        for body in [
            EntityBody {
                min: [f64::NAN, 64., 10.],
                max: [1., 65., 11.],
                ..Default::default()
            },
            EntityBody {
                min: [0., 64., 10.],
                max: [f64::INFINITY, 65., 11.],
                ..Default::default()
            },
            EntityBody {
                min: [0., 64., 10.],
                max: [1., 63., 11.],
                ..Default::default()
            },
        ] {
            assert!(!noble_neighborhood_allows(Some(body), never_query));
        }
    }

    #[test]
    fn golem_census_inflates_the_actual_body_and_counts_only_recruits() {
        let body = EntityBody {
            min: [-0.75, 64., 9.25],
            max: [0.75, 66.625, 10.75],
            ..Default::default()
        };
        // A recruit in this side sliver intersects the source's actual
        // expanded box but not the old 32-block cube around the feet.
        let recruit = EntityBody {
            min: [32.25, 64., 9.75],
            max: [32.75, 65.75, 10.25],
            ..Default::default()
        };
        assert_eq!(
            golem_neighborhood_count(Some(body), |min, max| {
                assert_eq!(min, [-32.75, 32., -22.75]);
                assert_eq!(max, [32.75, 98.625, 42.75]);
                let overlaps = (0..3)
                    .all(|axis| recruit.min[axis] < max[axis] && recruit.max[axis] > min[axis]);
                assert!(overlaps);
                (8, 3, usize::from(overlaps))
            }),
            Some(1)
        );
        assert_eq!(
            golem_neighborhood_count(Some(body), |_, _| (8, 3, 0)),
            Some(0)
        );
        let never_query = |_, _| panic!("missing or invalid golem body must not query");
        assert_eq!(golem_neighborhood_count(None, never_query), None);
        let invalid = EntityBody {
            min: [0., 64., 10.],
            max: [f64::NAN, 65., 11.],
            ..Default::default()
        };
        assert_eq!(golem_neighborhood_count(Some(invalid), never_query), None);
    }
}
