//! Loaded visitor reactions from 2.0.2 DeepOneReactToPlayerGoal.

pub(crate) mod corner;
mod stalk;

use moddedmc_api::{
    RegistrationError, Registry,
    content::World,
    entities::{self, ENTITY_ALIVE, Entity},
    equipment,
    mob_ai::{self, Goal, StatefulGoal, goal_control},
    mobs, tags,
};

use crate::{
    deep_one_barter, deep_one_knight,
    deep_one_reputation::{self, Reaction, distance2},
    magic_conch,
};

pub(crate) fn register(reg: &mut Registry<'_>, kind: &str) -> Result<(), RegistrationError> {
    mob_ai::require_stateful_goals()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add::<Follow>(
            reg,
            &Goal {
                kind,
                key: 0x646f_2d73_6f63_6961,
                priority: 2,
                controls: goal_control::MOVE | goal_control::LOOK | goal_control::REDUCED_TICK,
            },
        )
}

#[derive(Default)]
struct Follow {
    player: Option<i32>,
    reaction: Option<Reaction>,
    refresh: i32,
    look: i32,
    following: bool,
    stalking: stalk::Stalking,
    cornered: Option<corner::Cornered>,
}

fn reaction(mob: Entity<'_>, player: Entity<'_>, points: i32) -> Reaction {
    if mobs::require()
        .ok()
        .and_then(|mobs| mobs.uuid(player))
        .is_some_and(|uuid| magic_conch::called_by(mob, uuid))
    {
        Reaction::Helpful
    } else {
        Reaction::from_points(points)
    }
}

fn can_socialize(world: World<'_>, mob: Entity<'_>) -> bool {
    !deep_one_barter::combat_locked(world, mob)
        && !deep_one_knight::searching_trident(mob)
        && mob_ai::require().is_ok_and(|ai| ai.target(mob).is_none())
}

fn social_distance(reaction: Reaction) -> Option<(f64, f64, f32)> {
    match reaction {
        Reaction::Neutral => Some((10., 25., 0.1)),
        Reaction::Helpful => Some((8., 30., 0.4)),
        Reaction::Stalking | Reaction::Aggressive => None,
    }
}

fn reaction_bounds(reaction: Reaction) -> (f64, f64) {
    match reaction {
        Reaction::Stalking => (0., 80.),
        Reaction::Aggressive => (0., 40.),
        Reaction::Neutral => (10., 25.),
        Reaction::Helpful => (8., 30.),
    }
}

fn player_eligible(mob: Entity<'_>, player: Entity<'_>, reaction: Reaction) -> bool {
    if player.flags() & ENTITY_ALIVE == 0 || player.is_pickable() != Some(true) {
        return false;
    }
    if reaction == Reaction::Stalking
        && !player
            .view()
            .zip(mob.view())
            .is_some_and(|(player, own)| player.position[1] <= own.position[1] + 15.)
    {
        return false;
    }
    if matches!(reaction, Reaction::Neutral | Reaction::Stalking) {
        // These reactions reject an out-of-water visitor when the Deep One is wet.
        return player.water_contact().is_some_and(|wet| wet.0)
            || mob.water_contact().is_some_and(|wet| !wet.0);
    }
    if reaction == Reaction::Aggressive {
        return mobs::require().is_ok_and(|mobs| {
            magic_conch::is_summoned(mob) || mobs.game_mode(player).is_some_and(|mode| mode != 1)
        });
    }
    true
}

fn points(world: World<'_>, player: Entity<'_>) -> Option<i32> {
    deep_one_reputation::donor_points(world, mobs::require().ok()?.uuid(player)?)
}

fn find_player(world: World<'_>, mob: Entity<'_>) -> Option<(i32, Reaction)> {
    let (api, ai, body, view) = (
        entities::require().ok()?,
        mob_ai::require().ok()?,
        mob.body()?,
        mob.view()?,
    );
    let mut best: Option<(i32, f64, i32, Reaction)> = None;
    for id in api.players(world) {
        api.with_entity(world, id, |player| {
            let (Some(player_view), Some(bounds), Some(points)) =
                (player.view(), player.body(), points(world, player))
            else {
                return;
            };
            if (0..3).any(|axis| {
                bounds.max[axis] <= body.min[axis] - 80. || bounds.min[axis] >= body.max[axis] + 80.
            }) {
                return;
            }
            let dist = distance2(player_view.position, view.position);
            // Released selection replaces the best when *either* closer
            // or better regarded, not a distance tie-break on reputation.
            if best.is_none_or(|(_, previous, rep, _)| dist < previous || points > rep)
                && ai.can_see(mob, player)
            {
                best = Some((id, dist, points, reaction(mob, player, points)));
            }
        });
    }
    let (id, _, _, reaction) = best?;
    api.with_entity(world, id, |player| {
        player_eligible(mob, player, reaction).then_some((id, reaction))
    })?
}

fn tends_to_look(player: Entity<'_>, mob: Entity<'_>, speed: f32) -> f32 {
    if magic_conch::is_summoned(mob) {
        return speed * 1000.;
    }
    let holding_barter = equipment::require().is_ok_and(|eq| {
        tags::require().is_ok_and(|tags| {
            [true, false].into_iter().any(|main| {
                eq.living_held_item(player, main)
                    .is_some_and(|id| tags.contains("item", deep_one_barter::TAG, &id))
            })
        })
    });
    speed * if holding_barter { 0.2 } else { 0.1 }
}

fn helpful_defense(world: World<'_>, mob: Entity<'_>, player: Entity<'_>) {
    let (Ok(ai), Ok(api), Some(target)) = (
        mob_ai::require(),
        entities::require(),
        magic_conch::target_to_copy(world, player),
    ) else {
        return;
    };
    let permitted = api
        .with_entity(world, target, |target| {
            target.is_attackable() == Some(true)
                && !deep_one_reputation::friendly_to(world, mob, target)
        })
        .unwrap_or(false);
    if permitted {
        ai.set_target(world, mob, Some(target));
    }
}

impl StatefulGoal for Follow {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        if !can_socialize(world, mob)
            || (world.game_time().is_none_or(|tick| tick % 20 != 0)
                && mob.combat_random_int(15) != Some(0))
        {
            return false;
        }
        self.preselect(world, mob)
    }

    fn start(&mut self, _: World<'_>, mob: Entity<'_>) {
        self.stalking.start();
        self.refresh = 20 + mob.combat_random_int(40).unwrap_or(0);
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Some(id), Some(reaction), Some(origin), Ok(api)) =
            (self.player, self.reaction, mob.view(), entities::require())
        else {
            return false;
        };
        if self.cornered.is_some() {
            return !deep_one_barter::combat_locked(world, mob)
                && api
                    .with_entity(world, id, |player| {
                        player.flags() & ENTITY_ALIVE != 0
                            && player.is_pickable() == Some(true)
                            && player
                                .view()
                                .is_some_and(|at| distance2(at.position, origin.position) < 100.)
                    })
                    .unwrap_or(false);
        }
        let (min, max) = reaction_bounds(reaction);
        can_socialize(world, mob)
            && api
                .with_entity(world, id, |player| {
                    player_eligible(mob, player, reaction)
                        && player.view().is_some_and(|at| {
                            (min * min..=max * max)
                                .contains(&distance2(at.position, origin.position))
                        })
                })
                .unwrap_or(false)
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(id), Ok(api), Ok(ai), Some(origin)) = (
            self.player,
            entities::require(),
            mob_ai::require(),
            mob.view(),
        ) else {
            return;
        };
        api.with_entity(world, id, |player| {
            if let Some(cornered) = &mut self.cornered {
                cornered.tick(world, mob, player, ai);
                return;
            }
            let Some(at) = player.view() else {
                return;
            };
            if self.refresh < 0 {
                let next = points(world, player).map(|points| reaction(mob, player, points));
                if next != self.reaction {
                    ai.stop(mob);
                    self.reaction = next;
                }
                self.refresh = 20 + mob.combat_random_int(40).unwrap_or(0);
            }
            self.refresh -= 1;
            if self.reaction == Some(Reaction::Stalking) {
                if self.stalking.tick(mob, player, ai) {
                    ai.stop(mob);
                    ai.set_navigator(mob, moddedmc_api::abi::MobNavigator::Ground);
                    self.cornered = Some(corner::Cornered::default());
                }
                return;
            }
            if self.reaction == Some(Reaction::Aggressive) {
                if mobs::require()
                    .is_ok_and(|mobs| mobs.game_mode(player).is_some_and(|mode| mode != 1))
                {
                    ai.set_target(world, mob, Some(id));
                }
                return;
            }
            let Some((_, _, speed)) = self.reaction.and_then(social_distance) else {
                return;
            };
            if self.reaction == Some(Reaction::Helpful) {
                helpful_defense(world, mob, player);
            }
            if self.look <= 0
                && mob
                    .combat_random_float()
                    .is_some_and(|roll| roll < tends_to_look(player, mob, speed))
            {
                self.look = 10 + mob.combat_random_int(20).unwrap_or(0);
            }
            if self.look > 0 {
                let [x, y, z] = at.position;
                if let Some(eye) = player.eye_height() {
                    ai.look_at(mob, [x, y + eye, z]);
                }
                self.look -= 1;
            }
            let dist = distance2(at.position, origin.position);
            if self.following {
                if dist < 16. {
                    self.following = false;
                    ai.stop(mob);
                } else {
                    ai.walk_to(mob, at.position, 1.);
                }
            } else if dist > 100.
                && mob
                    .combat_random_float()
                    .is_some_and(|roll| roll < speed * 0.2)
            {
                self.following = true;
            }
        });
    }

    fn stop(&mut self, _: World<'_>, _: Entity<'_>) {
        // The released stop resets following but doesn't reset the friendly
        // look timer or explicitly erase the native navigation path.
        self.following = false;
        self.player = None;
        self.reaction = None;
        self.stalking.stop();
        self.cornered = None;
    }
}

impl Follow {
    fn preselect(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let Some((id, reaction)) = find_player(world, mob) else {
            return false;
        };
        self.player = Some(id);
        self.reaction = Some(reaction);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reputation_bounds_and_follow_rates_match_the_release() {
        assert_eq!(social_distance(Reaction::Stalking), None);
        assert_eq!(social_distance(Reaction::Aggressive), None);
        assert_eq!(social_distance(Reaction::Neutral), Some((10., 25., 0.1)));
        assert_eq!(social_distance(Reaction::Helpful), Some((8., 30., 0.4)));
        assert_eq!(reaction_bounds(Reaction::Stalking), (0., 80.));
        assert_eq!(reaction_bounds(Reaction::Aggressive), (0., 40.));
    }
}
