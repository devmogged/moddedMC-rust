//! ActWaryGoal, RunAndPoofGoal and FavorBlockGoal from Quark 4.1-490.
//! The native selector owns priority, movement controls and interruption.
use std::{
    collections::BTreeMap,
    sync::{Mutex, MutexGuard, OnceLock, PoisonError},
};

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::{NavigationQuery, NavigationRoute, Vec3},
    content::World,
    effects::SOUND_NEUTRAL,
    entities::{ENTITY_ALIVE, ENTITY_PLAYER, ENTITY_SNEAKING, Entity},
    mob_ai::{Goal, goal_control, goal_phase, native_goal_kind},
};

use super::{CONFIG, CONTENT, Config, HOST, Host, ID, model};
use crate::distance_squared;

const WARY: u64 = 1;
const RUN: u64 = 2;
const FAVOR: u64 = 4;

pub(super) fn register(
    host: &Host,
    reg: &mut Registry<'_>,
    config: &Config,
) -> Result<(), RegistrationError> {
    if config.tamable || config.drop_heart {
        let priority = if config.tamable { 0 } else { 3 };
        host.ai
            .add_vanilla_tempt(reg, ID, config.food, priority, 0.6, false)?;
    }
    for key in [WARY, RUN, FAVOR] {
        host.ai.add_goal(
            reg,
            &Goal {
                kind: ID,
                key,
                priority: key as u32,
                controls: goal_control::MOVE
                    | goal_control::REDUCED_TICK
                    | if key == WARY { 0 } else { goal_control::JUMP },
            },
        )?;
    }
    host.ai
        .add_navigation_goal(reg, ID, native_goal_kind::WATER_AVOIDING_WANDER, 5, 0.2)
}

#[derive(Default)]
struct Behavior {
    startled: bool,
    motion: BTreeMap<i32, Motion>,
    route: Option<(NavigationQuery, NavigationRoute)>,
    delay: i32,
    destination: Pos,
    timeout: i32,
    max_stay: i32,
}

struct Motion {
    pos: [f64; 3],
    speed: [f64; 3],
}

impl Motion {
    fn sudden(&mut self, at: [f64; 3]) -> bool {
        let delta = std::array::from_fn(|i| at[i] - self.pos[i]);
        let sudden = distance_squared(delta, self.speed) >= 0.01;
        self.pos = at;
        self.speed = delta;
        sudden
    }
}

static GOALS: Mutex<BTreeMap<i32, Behavior>> = Mutex::new(BTreeMap::new());

fn behaviors() -> MutexGuard<'static, BTreeMap<i32, Behavior>> {
    GOALS.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn startle(id: i32) {
    behaviors().entry(id).or_default().startled = true;
}

pub(super) fn forget(id: i32) {
    behaviors().remove(&id);
}

pub(in crate::mob_catalogue) fn goal(
    phase: u32,
    key: u64,
    world: World<'_>,
    mob: Entity<'_>,
) -> bool {
    let (Some(host), Some(config), Some(view)) = (HOST.get(), CONFIG.get(), mob.view()) else {
        return false;
    };
    if key == RUN && phase == goal_phase::STOP {
        if mob.flags() & ENTITY_ALIVE != 0 && !model::player_made(host, mob) {
            poof(host, world, mob, view.position);
        }
        return false;
    }
    if mob.flags() & ENTITY_ALIVE == 0 {
        return false;
    }
    // Host calls can re-enter a mod. Do not hold the map while calling them.
    let mut state = behaviors().remove(&mob.id()).unwrap_or_default();
    let result = match key {
        WARY => state.wary(host, config, world, mob, phase, view.position),
        RUN => state.run(host, world, mob, phase, view.position),
        FAVOR => state.favor(host, world, mob, phase, view.position),
        _ => false,
    };
    behaviors().insert(mob.id(), state);
    result
}

fn nearby(host: &Host, world: World<'_>, mob: Entity<'_>, radius: [f64; 3]) -> Vec<i32> {
    let Some(body) = mob.body() else {
        return Vec::new();
    };
    let min = std::array::from_fn(|i| body.min[i] - radius[i]);
    let max = std::array::from_fn(|i| body.max[i] + radius[i]);
    host.entities.entities_in(world, min, max, mob.id())
}

impl Behavior {
    fn wary(
        &mut self,
        host: &Host,
        config: &Config,
        world: World<'_>,
        mob: Entity<'_>,
        phase: u32,
        at: [f64; 3],
    ) -> bool {
        match phase {
            goal_phase::CAN_START | goal_phase::CONTINUE => {
                if self.startled || model::player_made(host, mob) {
                    return false;
                }
                let mut watching = false;
                for id in nearby(host, world, mob, [6.; 3]) {
                    let Some((pos, sneaking)) = host
                        .entities
                        .with_entity(world, id, |player| {
                            let view = player.view()?;
                            if view.kind & ENTITY_PLAYER == 0
                                || host.mobs.game_mode(player) == Some(1)
                                || distance_squared(at, view.position) >= 36.
                            {
                                return None;
                            }
                            Some((view.position, player.flags() & ENTITY_SNEAKING != 0))
                        })
                        .flatten()
                    else {
                        continue;
                    };
                    watching = true;
                    if !sneaking {
                        self.startled = true;
                        return false;
                    }
                    if config.cautious {
                        let last = self.motion.entry(id).or_insert(Motion {
                            pos,
                            speed: [0.; 3],
                        });
                        self.startled = last.sudden(pos);
                        return !self.startled;
                    }
                }
                watching
            }
            goal_phase::TICK => {
                if !host.ai.navigating(mob)
                    && world.random_int(60) == Some(0)
                    && let Some(target) = host.ai.random_ground_position(mob, 10, 7, false)
                {
                    host.ai.walk_to(mob, target, 0.1);
                }
                true
            }
            goal_phase::STOP => {
                host.ai.stop(mob);
                false
            }
            _ => true,
        }
    }

    fn run(
        &mut self,
        host: &Host,
        world: World<'_>,
        mob: Entity<'_>,
        phase: u32,
        at: [f64; 3],
    ) -> bool {
        match phase {
            goal_phase::CAN_START => {
                if !self.startled || model::player_made(host, mob) {
                    return false;
                }
                let Some(from) =
                    nearby(host, world, mob, [4., 3., 4.])
                        .into_iter()
                        .find_map(|id| {
                            host.entities
                                .with_entity(world, id, |player| {
                                    let view = player.view()?;
                                    if view.kind & ENTITY_PLAYER == 0
                                        || player.flags() & ENTITY_ALIVE == 0
                                        || !matches!(host.mobs.game_mode(player), Some(0 | 2))
                                        || host.mobs.allied(mob, player)
                                    {
                                        return None;
                                    }
                                    let mut eyes = at;
                                    eyes[1] += mob.eye_height()?;
                                    let height = player.eye_height()?;
                                    (0..=8)
                                        .any(|i| {
                                            let mut target = view.position;
                                            target[1] += height * f64::from(i) / 8.;
                                            world
                                                .raycast(eyes, target, Some(mob.id()))
                                                .is_some_and(|(block, _)| block.is_none())
                                        })
                                        .then_some(view.position)
                                })
                                .flatten()
                        })
                else {
                    return false;
                };
                self.route = None;
                let Some(target) = host.ai.random_ground_position(mob, 16, 7, false) else {
                    return true;
                };
                if distance_squared(target, from) < distance_squared(at, from) {
                    return false;
                }
                let query = NavigationQuery {
                    target: Vec3(target),
                    max_nodes: 128,
                    avoid_water: false,
                };
                self.route = host
                    .ai
                    .navigation_route(mob, query)
                    .map(|route| (query, route));
                self.route.is_some()
            }
            goal_phase::START => {
                if let Some((query, route)) = self.route {
                    host.ai
                        .follow_navigation_route(mob, query, route.endpoint.0, 0.5);
                }
                host.effects.play_sound(
                    world,
                    at,
                    "quark:entity.stoneling.meep",
                    SOUND_NEUTRAL,
                    1.,
                    1.,
                );
                true
            }
            goal_phase::CONTINUE => {
                self.route.is_some() && host.ai.navigating(mob) && !blocked(world, mob, at)
            }
            _ => true,
        }
    }

    fn favor(
        &mut self,
        host: &Host,
        world: World<'_>,
        mob: Entity<'_>,
        phase: u32,
        at: [f64; 3],
    ) -> bool {
        let target = self.destination;
        let mut above = [
            f64::from(target.x) + 0.5,
            f64::from(target.y) + 1.,
            f64::from(target.z) + 0.5,
        ];
        match phase {
            goal_phase::CAN_START => {
                if self.delay > 0 {
                    self.delay -= 1;
                    return false;
                }
                self.delay = 200 + world.random_int(200).unwrap_or(0);
                let range = mob
                    .attribute_value("minecraft:follow_range")
                    .unwrap_or(0.)
                    .ceil() as i32;
                let Some(pos) = find_ore(host, world, at, range) else {
                    return false;
                };
                self.destination = pos;
                true
            }
            goal_phase::CONTINUE => {
                let mut state = [0];
                (-self.max_stay..=1200).contains(&self.timeout)
                    && world.read(&[target], &mut state)
                    && ores(host).contains(&state[0])
            }
            goal_phase::START => {
                host.ai.walk_to(mob, above, 0.2);
                self.timeout = 0;
                let bound = 1200 + world.random_int(1200).unwrap_or(0);
                self.max_stay = 1200 + world.random_int(bound).unwrap_or(0);
                true
            }
            goal_phase::TICK => {
                above[1] += 0.5;
                if distance_squared(at, above) > 1. {
                    self.timeout += 1;
                    if self.timeout % 40 == 0 {
                        above[1] -= 0.5;
                        host.ai.walk_to(mob, above, 0.2);
                    }
                } else {
                    self.timeout -= 1;
                }
                true
            }
            _ => true,
        }
    }
}

fn blocked(world: World<'_>, mob: Entity<'_>, [x, y, z]: [f64; 3]) -> bool {
    let (Some(eye), Some(body)) = (mob.eye_height(), mob.body()) else {
        return false;
    };
    let offset = (body.max[0] - body.min[0]) * 0.4;
    // RunAndPoofGoal in 4.1-490 passes k, j, l to the mutable position.
    for dx in [-0.05, 0.05] {
        for dy in [-offset, offset] {
            for dz in [-offset, offset] {
                let pos = Pos {
                    x: (y + dy).floor() as i32,
                    y: (x + dx + eye).floor() as i32,
                    z: (z + dz).floor() as i32,
                };
                if world.block_solid(pos) == Some(true) {
                    return true;
                }
            }
        }
    }
    false
}

fn poof(host: &Host, world: World<'_>, mob: Entity<'_>, at: [f64; 3]) {
    host.effects
        .particles(world, "minecraft:cloud", at, [0.5; 3], 0.1, 40);
    host.effects
        .particles(world, "minecraft:explosion", at, [0.5; 3], 0., 20);
    let mut passengers = host.mobs.passengers(mob);
    while let Some(id) = passengers.pop() {
        host.entities.with_entity(world, id, |rider| {
            passengers.extend(host.mobs.passengers(rider));
            if rider.view().is_some_and(|v| v.kind & ENTITY_PLAYER == 0) {
                rider.discard();
            }
        });
    }
    model::remove(world, mob.id());
    mob.discard();
}

fn ores(host: &Host) -> &'static [u32] {
    static ORES: OnceLock<Vec<u32>> = OnceLock::new();
    ORES.get_or_init(|| {
        let Some(content) = CONTENT.get() else {
            return Vec::new();
        };
        let mut names = host
            .tags
            .values("block", "c:ores/diamond")
            .unwrap_or_default();
        names.extend([
            "minecraft:diamond_ore".to_owned(),
            "minecraft:deepslate_diamond_ore".to_owned(),
        ]);
        names.iter().filter_map(|id| content.state(id)).collect()
    })
}

fn shifts(limit: i32) -> impl Iterator<Item = i32> {
    std::iter::once(0).chain((1..=limit).flat_map(|n| [n, -n]))
}

fn ring(pos: Pos, r: i32, out: &mut Vec<Pos>) {
    out.clear();
    for dx in shifts(r) {
        let mut add = |dz| {
            out.push(Pos {
                x: pos.x + dx,
                y: pos.y,
                z: pos.z + dz,
            })
        };
        if dx.abs() == r {
            shifts(r).for_each(add);
        } else {
            add(r);
            add(-r);
        }
    }
}

fn find_ore(host: &Host, world: World<'_>, at: [f64; 3], range: i32) -> Option<Pos> {
    let ids = ores(host);
    let [x, y, z] = at.map(|v| v.floor() as i32);
    let mut positions = Vec::new();
    let mut states = Vec::new();
    for dy in [-1, 0, -2] {
        for r in 0..range.clamp(0, 512) {
            ring(Pos { x, y: y + dy, z }, r, &mut positions);
            states.resize(positions.len(), 0);
            if world.read(&positions, &mut states)
                && let Some(index) = states.iter().position(|state| ids.contains(state))
            {
                return Some(positions[index]);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cautious_stonelings_detect_changes_in_speed_not_speed_alone() {
        let mut motion = Motion {
            pos: [0.; 3],
            speed: [0.; 3],
        };
        assert!(!motion.sudden([0.08, 0., 0.]));
        assert!(!motion.sudden([0.22, 0., 0.]));
        assert!(motion.sudden([0.22, 0., 0.]));
    }

    #[test]
    fn diamond_search_checks_z_edges_before_equally_near_x_edges() {
        let mut cells = Vec::new();
        ring(Pos::default(), 0, &mut cells);
        assert_eq!(cells, [Pos::default()]);
        ring(Pos::default(), 1, &mut cells);
        assert_eq!(
            cells.iter().map(|p| (p.x, p.z)).collect::<Vec<_>>(),
            [
                (0, 1),
                (0, -1),
                (1, 0),
                (1, 1),
                (1, -1),
                (-1, 0),
                (-1, 1),
                (-1, -1)
            ]
        );
    }
}
