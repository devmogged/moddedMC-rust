//! Goal-local timers are transient. Only Quark's saved fields live in the mob payload.
mod furnace;

use std::{
    collections::BTreeMap,
    sync::{Mutex, MutexGuard, PoisonError},
};

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::ENTITY_PASSENGER,
    content::World,
    entities::{ENTITY_ALIVE, ENTITY_LIVING, Entity, EntityChange, SET_MOTION},
    mob_ai::{Goal, goal_control, goal_phase},
};

use super::{
    FOXHOUND, HOST, Host, IGNORE_SKYLIGHT, State, block, interaction, model, restore_health,
};
use crate::{distance_squared, is_air};

const DARKNESS: u64 = 3;
const DELIVER: u64 = 5;
const LIT: u64 = 6;
const UNLIT: u64 = 7;
const BEG: u64 = 12;

#[derive(Default)]
struct Behavior {
    rest: furnace::Rest,
    focus: Option<Pos>,
    cooldown: u8,
    interested: Option<i32>,
    look_time: i32,
    jump_time: i32,
    recalc: i32,
    ambient: i32,
    initialized: bool,
}

type Key = (usize, i32);
static LIVE: Mutex<BTreeMap<Key, Behavior>> = Mutex::new(BTreeMap::new());

fn live() -> MutexGuard<'static, BTreeMap<Key, Behavior>> {
    LIVE.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn register(
    reg: &mut Registry<'_>,
    host: &Host,
    kind: &str,
) -> Result<(), RegistrationError> {
    let goals: &[(u64, u32)] = if kind == FOXHOUND {
        &[
            (LIT, goal_control::MOVE | goal_control::JUMP),
            (UNLIT, goal_control::MOVE | goal_control::JUMP),
            (BEG, goal_control::LOOK | goal_control::REDUCED_TICK),
        ]
    } else {
        &[
            (
                DARKNESS,
                goal_control::MOVE | goal_control::LOOK | goal_control::REDUCED_TICK,
            ),
            (
                DELIVER,
                goal_control::MOVE | goal_control::LOOK | goal_control::REDUCED_TICK,
            ),
        ]
    };
    for &(key, controls) in goals {
        host.ai.add_goal(
            reg,
            &Goal {
                kind,
                key,
                priority: key as u32,
                controls,
            },
        )?;
    }
    Ok(())
}

pub(in crate::mob_catalogue) fn goal(
    phase: u32,
    key: u64,
    world: World<'_>,
    mob: Entity<'_>,
) -> bool {
    let (Some(host), Some(view)) = (HOST.get(), mob.view()) else {
        return false;
    };
    if mob.flags() & ENTITY_ALIVE == 0 {
        return false;
    }
    let id = (world.id(), mob.id());
    // Calls to the navigator and world can enter another mod callback.
    let mut ai = live().remove(&id).unwrap_or_default();
    let at = view.position;
    let result = match key {
        LIT | UNLIT => ai.rest.goal(host, world, mob, phase, key == LIT, at),
        BEG => ai.beg(host, world, mob, phase, at),
        DARKNESS => ai.bark(host, world, mob, phase, at),
        DELIVER => ai.deliver(host, world, mob, phase, at),
        _ => false,
    };
    live().insert(id, ai);
    result
}

pub(super) fn tick(
    host: &Host,
    world: World<'_>,
    mob: Entity<'_>,
    state: &mut State,
    fox: bool,
    at: [f64; 3],
) {
    let key = (world.id(), mob.id());
    let mut ai = live().remove(&key).unwrap_or_default();
    let owner = host.mobs.pet_owner(mob);
    if !ai.initialized {
        ai.initialized = true;
        ai.jump_time = 20;
        if owner.is_some() {
            restore_health(mob, fox, false);
        }
        model::show(host, world, mob, state, fox);
    }
    if fox {
        furnace::tick(host, world, mob, state, at, owner);
    } else {
        ai.focus(host, world, mob, state, at, owner);
    }
    ai.ambient += 1;
    if mob
        .world_random_int(1000)
        .is_some_and(|roll| roll < ai.ambient - 1)
    {
        ai.ambient = -80;
        model::ambient(host, world, mob, state, fox);
    }
    live().insert(key, ai);
}

fn online_owner(host: &Host, world: World<'_>, mob: Entity<'_>) -> Option<i32> {
    host.mobs.by_uuid(world, &host.mobs.pet_owner(mob)?)
}

#[derive(Clone, Copy)]
enum FocusOwner {
    Missing,
    Player { id: i32, light: bool },
    OtherLiving,
}

impl FocusOwner {
    fn absent(self) -> bool {
        matches!(self, Self::Missing | Self::Player { light: false, .. })
    }

    fn holding_player(self) -> Option<i32> {
        match self {
            Self::Player { id, light: true } => Some(id),
            _ => None,
        }
    }
}

// Shiba retains an existing focus for a non-player living owner, but only
// an actual player holding a light can initiate one or earn the advancement.
fn focus_owner(host: &Host, world: World<'_>, owner: Option<[u8; 16]>) -> FocusOwner {
    let Some(id) = owner.and_then(|uuid| host.mobs.by_uuid(world, &uuid)) else {
        return FocusOwner::Missing;
    };
    host.entities
        .with_entity(world, id, |actor| {
            if actor.as_player().is_some() {
                let light = [true, false].iter().any(|&hand| {
                    let item = host.equipment.living_held_item(actor, hand);
                    item.is_some_and(|item| host.tags.contains("item", "quark:shiba_lights", &item))
                });
                FocusOwner::Player { id, light }
            } else if actor.view().is_some_and(|v| v.kind & ENTITY_LIVING != 0) {
                FocusOwner::OtherLiving
            } else {
                FocusOwner::Missing
            }
        })
        .unwrap_or(FocusOwner::Missing)
}

fn dark_spot(world: World<'_>, mob: Entity<'_>, eyes: [f64; 3], pos: Pos) -> bool {
    let above = [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 1.5,
        f64::from(pos.z) + 0.5,
    ];
    distance_squared(eyes, above) <= 100.
        && world.block_state(pos).is_some_and(is_air)
        && world.block_solid_render(Pos {
            y: pos.y - 1,
            ..pos
        }) == Some(true)
        && world.raw_brightness(pos, 15) == Some(0)
        && (!IGNORE_SKYLIGHT.get().copied().unwrap_or_default() || !world.can_see_sky(pos))
        && matches!(world.raycast(eyes, above, Some(mob.id())), Some((None, _)))
}

impl Behavior {
    fn focus(
        &mut self,
        host: &Host,
        world: World<'_>,
        mob: Entity<'_>,
        state: &State,
        at: [f64; 3],
        owner: Option<[u8; 16]>,
    ) {
        self.cooldown = self.cooldown.saturating_sub(1);
        if state.sitting || host.mobs.leash_holder(mob).is_some() {
            self.focus = None;
            return;
        }
        let owner = focus_owner(host, world, owner);
        let holding = owner.holding_player();
        if let Some(pos) = self.focus {
            let lit = world.raw_brightness(pos, 15).is_some_and(|b| b > 0);
            if lit || owner.absent() {
                self.focus = None;
                self.cooldown = 40;
                if lit && let Some(id) = holding {
                    host.entities.with_entity(world, id, |player| {
                        host.mobs.award_advancement(
                            player,
                            "quark:content/shiba_help",
                            "shiba_help",
                        );
                    });
                }
            }
        }
        if self.focus.is_some() || holding.is_none() || self.cooldown != 0 {
            return;
        }
        let origin = block(at);
        let mut eyes = at;
        eyes[1] += mob.eye_height().unwrap_or(0.68);
        let offset = || mob.world_random_int(21).unwrap_or(10) - 10;
        for _ in 0..20 {
            let pos = Pos {
                x: origin.x + offset(),
                y: origin.y + offset(),
                z: origin.z + offset(),
            };
            if dark_spot(world, mob, eyes, pos) {
                self.focus = Some(pos);
            }
        }
    }

    fn bark(
        &self,
        host: &Host,
        world: World<'_>,
        mob: Entity<'_>,
        phase: u32,
        [x, y, z]: [f64; 3],
    ) -> bool {
        let Some(pos) = self.focus else { return false };
        if phase == goal_phase::TICK {
            let spot = center(pos);
            host.ai.walk_to(mob, spot, 1.1);
            if mob.age().is_some_and(|ticks| ticks % 5 == 0)
                && let Some(state) = State::read(host, mob)
            {
                host.effects.particles(
                    world,
                    "minecraft:angry_villager",
                    [x, y + 0.5, z],
                    [0.25, 0.1, 0.25],
                    0.,
                    1,
                );
                host.ai.look_at(mob, spot);
                model::ambient(host, world, mob, &state, false);
            }
        }
        true
    }

    fn deliver(
        &mut self,
        host: &Host,
        world: World<'_>,
        mob: Entity<'_>,
        phase: u32,
        at: [f64; 3],
    ) -> bool {
        if phase == goal_phase::STOP {
            host.ai.stop(mob);
            return false;
        }
        if mob.flags() & ENTITY_PASSENGER != 0
            || host.mobs.leash_holder(mob).is_some()
            || !State::read(host, mob).is_some_and(|s| s.mouth_item.is_some() && !s.sitting)
        {
            return false;
        }
        let Some(owner) = online_owner(host, world, mob)
            .and_then(|id| host.entities.with_entity(world, id, |player| player.view()))
            .flatten()
        else {
            return false;
        };
        let distance = distance_squared(at, owner.position);
        match phase {
            goal_phase::CAN_START => distance >= 1.,
            goal_phase::CONTINUE => host.ai.navigating(mob) && distance > 32. * 32.,
            goal_phase::START => {
                self.recalc = 0;
                true
            }
            goal_phase::TICK => {
                host.ai.look_at(mob, owner.position);
                self.recalc -= 1;
                if self.recalc <= 0 {
                    self.recalc = 10;
                    host.ai.walk_to(mob, owner.position, 1.1);
                }
                self.jump_time -= 1;
                if self.jump_time <= 0 {
                    self.jump_time = 10 + mob.world_random_int(5).unwrap_or_default();
                    if let Some(mut v) = mob.view().filter(|v| v.on_ground) {
                        v.motion[1] += 0.3;
                        mob.change(&EntityChange {
                            mask: SET_MOTION,
                            motion: v.motion,
                            ..EntityChange::default()
                        });
                    }
                }
                true
            }
            _ => false,
        }
    }

    fn beg(
        &mut self,
        host: &Host,
        world: World<'_>,
        mob: Entity<'_>,
        phase: u32,
        at: [f64; 3],
    ) -> bool {
        let tamed = host.mobs.pet_owner(mob).is_some();
        let position = |id| {
            host.entities
                .with_entity(world, id, |player| {
                    let view = player.view()?;
                    if player.flags() & ENTITY_ALIVE == 0
                        || host.mobs.game_mode(player) == Some(3)
                        || distance_squared(at, view.position) > 64.
                    {
                        return None;
                    }
                    let interested = [true, false].iter().any(|&hand| {
                        host.equipment
                            .living_held_item(player, hand)
                            .is_some_and(|item| {
                                if tamed {
                                    host.tags.contains("item", "minecraft:wolf_food", &item)
                                } else {
                                    item == "minecraft:coal"
                                        && interaction::safe_to_feed(host, world, player)
                                }
                            })
                    });
                    let mut eyes = view.position;
                    eyes[1] += player.eye_height().unwrap_or_default();
                    interested.then_some(eyes)
                })
                .flatten()
        };
        match phase {
            goal_phase::CAN_START => {
                self.interested = host
                    .entities
                    .players(world)
                    .into_iter()
                    .filter_map(|id| {
                        let eyes = position(id)?;
                        Some((id, distance_squared(at, eyes)))
                    })
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|v| v.0);
                self.interested.is_some()
            }
            goal_phase::START => {
                self.look_time = (40 + mob.world_random_int(40).unwrap_or_default()) / 2;
                true
            }
            goal_phase::CONTINUE => {
                self.look_time > 0 && self.interested.and_then(position).is_some()
            }
            goal_phase::TICK => {
                self.look_time -= 1;
                if let Some(eyes) = self.interested.and_then(position) {
                    host.ai.look_at(mob, eyes);
                }
                true
            }
            _ => {
                self.interested = None;
                false
            }
        }
    }
}

fn center(pos: Pos) -> [f64; 3] {
    [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y),
        f64::from(pos.z) + 0.5,
    ]
}

pub(super) fn remove(world: World<'_>, id: i32) {
    live().remove(&(world.id(), id));
}

pub(in crate::mob_catalogue) fn world_tick(world: World<'_>, tick: u64) {
    furnace::advance(world);
    if !tick.is_multiple_of(20) {
        return;
    }
    let Some(host) = HOST.get() else { return };
    let world_id = world.id();
    let ids: Vec<_> = live()
        .range((world_id, i32::MIN)..=(world_id, i32::MAX))
        .map(|(&(.., id), _)| id)
        .collect();
    for id in ids {
        if host.entities.with_entity(world, id, |_| ()).is_none() {
            remove(world, id);
            model::remove(world, id);
        }
    }
}

#[test]
fn shiba_focus_distinguishes_missing_player_lights_and_other_living_owners() {
    let missing = FocusOwner::Missing;
    assert!(missing.absent());
    assert_eq!(missing.holding_player(), None);
    let player_without_light = FocusOwner::Player {
        id: 17,
        light: false,
    };
    assert!(player_without_light.absent());
    assert_eq!(player_without_light.holding_player(), None);
    let player_with_light = FocusOwner::Player {
        id: 17,
        light: true,
    };
    assert!(!player_with_light.absent());
    assert_eq!(player_with_light.holding_player(), Some(17));
    let other_living = FocusOwner::OtherLiving;
    assert!(!other_living.absent());
    assert_eq!(other_living.holding_player(), None);
}
