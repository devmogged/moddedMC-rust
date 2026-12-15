//! CreatureAITargetItems from Alex's Mobs 1.22.9. Targets are item entities, not positions.
use moddedmc_api::{
    content::World,
    entities::{self, Entity},
    equipment,
    mob_ai::{self, goal_phase},
    mobs, stacks,
};
use serde::{Deserialize, Serialize};

use super::pack2_items::{distance_squared, edible_meat, item, tagged};
use super::release_diets::{pickup, pickup_heal};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Search {
    target: Option<(i32, [u8; 16])>,
    walk_cooldown: u8,
}

#[derive(Clone, Copy)]
pub(super) enum Hunter {
    Komodo,
    SnowLeopard,
    TasmanianDevil,
    Tiger,
    WarpedToad,
}

pub(super) enum Step {
    Idle,
    Seeking,
    Ate {
        id: String,
        thrower: Option<[u8; 16]>,
    },
}

impl Hunter {
    fn accepts(self, id: &str, stack: &[u8]) -> bool {
        match self {
            Self::Komodo if tagged("alexsmobs:komodo_dragon_tameables", id) => true,
            Self::TasmanianDevil if id == "minecraft:bone" => true,
            Self::Tiger if id == "minecraft:rotten_flesh" => false,
            Self::WarpedToad => tagged(pickup::WARPED_TOAD, id),
            _ => edible_meat(id, stack),
        }
    }

    fn minimum_age(self) -> i32 {
        match self {
            Self::Komodo | Self::WarpedToad => 0,
            Self::Tiger => 10,
            Self::SnowLeopard | Self::TasmanianDevil => 30,
        }
    }
}

fn empty_hand(mob: Entity<'_>) -> bool {
    equipment::require().is_ok_and(|eq| {
        eq.living_held_item(mob, true)
            .is_none_or(|id| id == "minecraft:air")
    })
}

impl Search {
    pub fn active(&self) -> bool {
        self.target.is_some()
    }

    pub fn step(&mut self, hunter: Hunter, phase: u32, world: World<'_>, mob: Entity<'_>) -> Step {
        let (Ok(ai), Ok(entities), Ok(mobs), Ok(stacks), Some(view)) = (
            mob_ai::require(),
            entities::require(),
            mobs::require(),
            stacks::require(),
            mob.view(),
        ) else {
            return Step::Idle;
        };
        if phase == goal_phase::STOP {
            self.target = None;
            ai.stop(mob);
            return Step::Idle;
        }
        let food = |drop: Entity<'_>| {
            if drop.age()? <= hunter.minimum_age() {
                return None;
            }
            let bytes = stacks.entity_stack(drop)?;
            let id = item(&bytes)?;
            hunter.accepts(&id, &bytes).then_some((id, bytes))
        };
        let at = view.position;
        if phase == goal_phase::CAN_START {
            self.target = None;
            if mob.vehicle().is_some()
                || mobs.controlling_passenger(mob).is_some()
                || !empty_hand(mob)
            {
                return Step::Idle;
            }
            let periodic = world.game_time().is_some_and(|t| t % 10 == 0);
            if (ai.idle_ticks(mob).unwrap_or(0) >= 100 && !periodic)
                || (super::random(10) != 0 && !periodic)
            {
                return Step::Idle;
            }
            // The source uses a box of radius nine around position + (0.5, 0.5, 0.5).
            self.target = entities
                .entities_matching(
                    world,
                    at.map(|p| p - 8.5),
                    at.map(|p| p + 9.5),
                    mob.id(),
                    entities::ENTITY_HANGING | entities::ENTITY_PUSH_IGNORED,
                )
                .into_iter()
                .filter_map(|id| {
                    entities
                        .with_entity(world, id, |drop| {
                            let target = drop.view()?;
                            if target.kind & entities::ENTITY_ITEM == 0 {
                                return None;
                            }
                            food(drop)?;
                            Some((
                                (id, mobs.uuid(drop)?),
                                distance_squared(at, target.position),
                            ))
                        })
                        .flatten()
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(target, _)| target);
            return if self.active() {
                Step::Seeking
            } else {
                Step::Idle
            };
        }

        let Some((id, uuid)) = self.target else {
            return Step::Idle;
        };
        if phase == goal_phase::CONTINUE && !ai.navigating(mob) {
            return Step::Idle;
        }
        entities
            .with_entity(world, id, |drop| {
                if mobs.uuid(drop) != Some(uuid) {
                    return Step::Idle;
                }
                let (Some(target), Some((id, bytes))) = (drop.view(), food(drop)) else {
                    return Step::Idle;
                };
                if matches!(phase, goal_phase::START | goal_phase::TICK) {
                    if self.walk_cooldown == 0 {
                        ai.walk_to(mob, target.position, 1.);
                        self.walk_cooldown = 30 + super::random(40) as u8;
                    } else {
                        self.walk_cooldown -= 1;
                    }
                }
                let reach = if matches!(hunter, Hunter::Tiger) {
                    3.
                } else {
                    2.
                };
                if phase == goal_phase::TICK
                    && distance_squared(at, target.position) < reach
                    && empty_hand(mob)
                {
                    let thrower = stacks.thrower(drop);
                    if stacks.take_one(drop, &bytes).is_some() {
                        self.target = None;
                        ai.stop(mob);
                        return Step::Ate { id, thrower };
                    }
                }
                Step::Seeking
            })
            .unwrap_or(Step::Idle)
    }
}

pub(super) fn komodo(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    // Keep the search separate from the dragon's saved spit timer.
    forage(
        phase,
        world,
        mob,
        Hunter::Komodo,
        "alexsmobs:komodo_food_search",
        pickup_heal::KOMODO_DRAGON,
    )
}

pub(super) fn warped_toad(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    forage(
        phase,
        world,
        mob,
        Hunter::WarpedToad,
        "alexsmobs:warped_toad_food_search",
        pickup_heal::WARPED_TOAD,
    )
}

fn forage(
    phase: u32,
    world: World<'_>,
    mob: Entity<'_>,
    hunter: Hunter,
    key: &str,
    heal: f32,
) -> bool {
    let mut search: Search = mob
        .opaque_data(key)
        .and_then(|raw| serde_json::from_slice(&raw).ok())
        .unwrap_or_default();
    let previous = search;
    let step = search.step(hunter, phase, world, mob);
    if search != previous
        && let Ok(raw) = serde_json::to_vec(&search)
    {
        mob.set_opaque_data(key, &raw);
    }
    if matches!(step, Step::Ate { .. })
        && let Ok(mobs) = mobs::require()
    {
        mobs.heal(mob, heal);
    }
    matches!(step, Step::Seeking)
}
