//! Owner-scoped authored routes, stored on the server for the chat fallback.
use std::sync::{Mutex, OnceLock};

use moddedmc_api::{
    Command, InterfaceUnavailable, RegistrationError, Registry,
    abi::{goal_phase, heightmap},
    commands::{Argument, Commands, Node},
    content::World,
    entities::{ENTITY_ALIVE, Entity},
    saved_data::{self, Key, SavedData},
    tick_count,
};
use serde::{Deserialize, Serialize};

use crate::{
    ENTITIES, MOB_AI, MOBS, ai,
    model::{Class, Order, Recruit},
};

const FIRST: u64 = 1200;
const MAX_POINTS: usize = 512;
const MAX_ROUTES: usize = 32;
static SAVED: OnceLock<SavedData> = OnceLock::new();
static KEY: OnceLock<Key> = OnceLock::new();
static EDIT: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Waypoint {
    pub(crate) position: [i32; 3],
    pub(crate) wait: u16,
}

/// The leader receives a snapshot of the route, just as the Java server does.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ActiveRoute {
    points: Vec<Waypoint>,
    index: usize,
    remaining: u16,
}

impl ActiveRoute {
    fn new(points: Vec<Waypoint>, at: [f64; 3]) -> Option<Self> {
        if points.len() > MAX_POINTS || !points.iter().all(valid_point) {
            return None;
        }
        let distance = |p: &Waypoint| {
            (at[0] - f64::from(p.position[0])).powi(2) + (at[2] - f64::from(p.position[2])).powi(2)
        };
        let index = points
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| distance(a).total_cmp(&distance(b)))?
            .0;
        Some(Self {
            points,
            index,
            remaining: 0,
        })
    }

    fn advance(&mut self) {
        self.index = (self.index + 1) % self.points.len();
        self.remaining = 0;
    }

    fn arrive(&mut self) {
        if self.remaining == 0 {
            self.remaining = self.points[self.index].wait;
        } else {
            self.remaining -= 1;
        }
        if self.remaining == 0 {
            self.advance();
        }
    }

    pub(crate) fn encode(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&(self.index as u16).to_le_bytes());
        out.extend_from_slice(&self.remaining.to_le_bytes());
        for point in &self.points {
            for coordinate in point.position {
                out.extend_from_slice(&coordinate.to_le_bytes());
            }
            out.extend_from_slice(&point.wait.to_le_bytes());
        }
    }

    pub(crate) fn decode(raw: &[u8]) -> Option<Self> {
        let index = usize::from(u16::from_le_bytes(raw.get(..2)?.try_into().ok()?));
        let remaining = u16::from_le_bytes(raw.get(2..4)?.try_into().ok()?);
        let (chunks, remainder) = raw.get(4..)?.as_chunks::<14>();
        if !remainder.is_empty() || chunks.len() > MAX_POINTS || index >= chunks.len() {
            return None;
        }
        let mut points = Vec::with_capacity(chunks.len());
        for chunk in chunks {
            let point = Waypoint {
                position: [
                    i32::from_le_bytes(chunk[..4].try_into().ok()?),
                    i32::from_le_bytes(chunk[4..8].try_into().ok()?),
                    i32::from_le_bytes(chunk[8..12].try_into().ok()?),
                ],
                wait: u16::from_le_bytes(chunk[12..].try_into().ok()?),
            };
            if !valid_point(&point) {
                return None;
            }
            points.push(point);
        }
        if remaining > points[index].wait {
            return None;
        }
        Some(Self {
            points,
            index,
            remaining,
        })
    }
}

pub(crate) fn goal(phase: u32, world: World<'_>, mob: Entity<'_>, state: &Recruit) -> bool {
    let (Some(route), Some(ai), Some(mobs)) = (&state.route, MOB_AI.get(), MOBS.get()) else {
        return false;
    };
    if phase == goal_phase::STOP {
        ai.stop(mob);
        return false;
    }
    if matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE) {
        return true;
    }
    if phase != goal_phase::START && (phase != goal_phase::TICK || !tick_count().is_multiple_of(20))
    {
        return false;
    }
    let [x, _, z] = route.points[route.index].position;
    let Some(y) = world.surface_height(x, z, heightmap::WORLD_SURFACE) else {
        ai.stop(mob);
        return false;
    };
    let target = [f64::from(x) + 0.5, f64::from(y), f64::from(z) + 0.5];
    let Some(position) = mob.view().map(|v| v.position) else {
        return false;
    };
    let squared: f64 = position
        .into_iter()
        .zip(target)
        .map(|(a, b)| (a - b).powi(2))
        .sum();
    if squared > 5.0 {
        let _ = ai.walk_to(mob, target, 1.0);
    } else {
        ai.stop(mob);
        if phase == goal_phase::TICK {
            let mut updated = state.clone();
            if let Some(route) = updated.route.as_mut() {
                route.arrive();
            }
            let _ = mobs.set_state(mob, &updated.encode());
        }
    }
    false
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Route {
    owner: [u8; 16],
    name: String,
    points: Vec<Waypoint>,
}

#[derive(Default, Serialize, Deserialize)]
struct Routes {
    routes: Vec<Route>,
}

fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 48 && !name.chars().any(char::is_control)
}

fn valid_point(point: &Waypoint) -> bool {
    point.position.iter().all(|n| n.unsigned_abs() < 30_000_000)
}

impl Routes {
    fn get(&self, owner: [u8; 16], name: &str) -> Option<&Route> {
        self.routes
            .iter()
            .find(|r| r.owner == owner && r.name == name)
    }

    fn get_mut(&mut self, owner: [u8; 16], name: &str) -> Option<&mut Route> {
        self.routes
            .iter_mut()
            .find(|r| r.owner == owner && r.name == name)
    }

    fn create(&mut self, owner: [u8; 16], name: &str) -> bool {
        if !valid_name(name)
            || self.get(owner, name).is_some()
            || self.routes.iter().filter(|r| r.owner == owner).count() >= MAX_ROUTES
        {
            return false;
        }
        self.routes.push(Route {
            owner,
            name: name.to_owned(),
            points: Vec::new(),
        });
        true
    }

    fn rename(&mut self, owner: [u8; 16], name: &str, new: &str) -> bool {
        if !valid_name(new) || self.get(owner, new).is_some() {
            return false;
        }
        let Some(route) = self.get_mut(owner, name) else {
            return false;
        };
        route.name = new.to_owned();
        true
    }

    fn delete(&mut self, owner: [u8; 16], name: &str) -> bool {
        let before = self.routes.len();
        self.routes.retain(|r| r.owner != owner || r.name != name);
        self.routes.len() != before
    }
}

impl Route {
    fn add(&mut self, point: Waypoint) -> bool {
        if self.points.len() >= MAX_POINTS || !valid_point(&point) {
            return false;
        }
        self.points.push(point);
        true
    }

    fn edit(&mut self, index: usize, point: Waypoint) -> bool {
        if !valid_point(&point) {
            return false;
        }
        let Some(existing) = self.points.get_mut(index) else {
            return false;
        };
        *existing = point;
        true
    }

    fn remove(&mut self, index: usize) -> bool {
        if index >= self.points.len() {
            return false;
        }
        self.points.remove(index);
        true
    }
}

pub(crate) fn initialize() -> Result<(), InterfaceUnavailable> {
    let _ = SAVED.set(saved_data::require()?);
    Ok(())
}

pub(crate) fn register(
    reg: &mut Registry<'_>,
    nodes: &mut Vec<Node<'static>>,
) -> Result<(), RegistrationError> {
    let saved = SAVED.get().ok_or(RegistrationError::InvalidDefinition)?;
    let _ = KEY.set(saved.register(reg, "authored_routes")?);
    let root = nodes.len() as u32;
    nodes.push(Node {
        parent: None,
        name: "route",
        argument: Argument::Literal,
        tag: None,
    });
    for (offset, (name, args)) in [
        ("list", &[][..]),
        ("create", &["name"][..]),
        ("rename", &["name", "new_name"][..]),
        ("delete", &["name"][..]),
        ("show", &["name"][..]),
        ("add", &["name", "x", "y", "z", "wait"][..]),
        ("edit", &["name", "index", "x", "y", "z", "wait"][..]),
        ("remove", &["name", "index"][..]),
        ("assign", &["name", "recruit"][..]),
        ("clear", &["recruit"][..]),
    ]
    .into_iter()
    .enumerate()
    {
        let tag = FIRST + offset as u64;
        let mut parent = nodes.len() as u32;
        nodes.push(Node {
            parent: Some(root),
            name,
            argument: Argument::Literal,
            tag: args.is_empty().then_some(tag),
        });
        for (i, &name) in args.iter().enumerate() {
            let next = nodes.len() as u32;
            let argument = match name {
                "x" | "y" | "z" => Argument::Integer {
                    min: -29_999_999,
                    max: 29_999_999,
                },
                "wait" => Argument::Integer {
                    min: 0,
                    max: i32::from(u16::MAX),
                },
                "index" => Argument::Integer {
                    min: 1,
                    max: MAX_POINTS as i32,
                },
                "recruit" => Argument::Entity,
                _ => Argument::String,
            };
            nodes.push(Node {
                parent: Some(parent),
                name,
                argument,
                tag: (i + 1 == args.len()).then_some(tag),
            });
            parent = next;
        }
    }
    Ok(())
}

pub(crate) fn handles(tag: u64) -> bool {
    (FIRST..FIRST + 10).contains(&tag)
}

pub(crate) fn command(tag: u64, command: Command<'_>, commands: Commands) -> i32 {
    let (Some(player), Some(mobs), Some(saved), Some(key)) =
        (command.player, MOBS.get(), SAVED.get(), KEY.get())
    else {
        return 0;
    };
    let name = commands.string(&command, "name").unwrap_or_default();
    let mut selected = None;
    if tag >= FIRST + 8
        && !commands.select(&command, "recruit", Argument::Entity, |_, entity, _| {
            selected = mobs.uuid(entity);
        })
    {
        return 0;
    }
    let index = commands
        .integer(&command, "index")
        .and_then(|i| usize::try_from(i).ok())
        .and_then(|i| i.checked_sub(1));
    let point = (|| {
        Some(Waypoint {
            position: [
                commands.integer(&command, "x")?,
                commands.integer(&command, "y")?,
                commands.integer(&command, "z")?,
            ],
            wait: u16::try_from(commands.integer(&command, "wait")?).ok()?,
        })
    })();
    let _lock = EDIT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let result = player
        .with_entity_context(|world, sender| {
            let owner = mobs.uuid(sender)?;
            if tag == FIRST + 9 {
                return Some(assign(world, sender, owner, selected?, None));
            }
            let mut routes = match saved.read(&world, *key) {
                Some(bytes) => match serde_json::from_slice::<Routes>(&bytes) {
                    Ok(routes) => routes,
                    Err(_) => return Some(Err("Saved routes are unreadable")),
                },
                None => Routes::default(),
            };
            let changed = match tag - FIRST {
                0 => {
                    let names: Vec<_> = routes
                        .routes
                        .iter()
                        .filter(|r| r.owner == owner)
                        .map(|r| r.name.as_str())
                        .collect();
                    command.reply(&format!("Routes: {}", names.join(", ")));
                    return Some(Ok(()));
                }
                1 => routes.create(owner, &name),
                2 => commands
                    .string(&command, "new_name")
                    .is_some_and(|new| routes.rename(owner, &name, &new)),
                3 => routes.delete(owner, &name),
                4 => {
                    let Some(route) = routes.get(owner, &name) else {
                        return Some(Err("Unknown owned route"));
                    };
                    command.reply(&format!("{}: {} waypoints", route.name, route.points.len()));
                    for (i, point) in route.points.iter().enumerate() {
                        let [x, y, z] = point.position;
                        command.reply(&format!("{}: {x} {y} {z}, wait {}s", i + 1, point.wait));
                    }
                    return Some(Ok(()));
                }
                5 => routes
                    .get_mut(owner, &name)
                    .is_some_and(|r| point.is_some_and(|p| r.add(p))),
                6 => routes
                    .get_mut(owner, &name)
                    .is_some_and(|r| index.zip(point).is_some_and(|(i, p)| r.edit(i, p))),
                7 => routes
                    .get_mut(owner, &name)
                    .is_some_and(|r| index.is_some_and(|i| r.remove(i))),
                8 => {
                    let Some(route) = routes.get(owner, &name) else {
                        return Some(Err("Unknown owned route"));
                    };
                    return Some(assign(world, sender, owner, selected?, Some(route)));
                }
                _ => false,
            };
            if !changed {
                return Some(Err("Invalid route change, name, or waypoint limit"));
            }
            let bytes = serde_json::to_vec(&routes).ok()?;
            Some(if saved.write(&world, *key, &bytes) {
                Ok(())
            } else {
                Err("Could not save routes")
            })
        })
        .flatten();
    match result {
        Some(Ok(())) => {
            match tag - FIRST {
                0 | 4 => {}
                8 => command.reply("Patrol route assigned and started"),
                9 => command.reply("Patrol route cleared"),
                _ => command.reply("Route saved"),
            }
            1
        }
        Some(Err(error)) => {
            command.reply(error);
            0
        }
        None => 0,
    }
}

fn assign(
    world: World<'_>,
    sender: Entity<'_>,
    owner: [u8; 16],
    selected: [u8; 16],
    route: Option<&Route>,
) -> Result<(), &'static str> {
    let (Some(mobs), Some(entities), Some(ai)) = (MOBS.get(), ENTITIES.get(), MOB_AI.get()) else {
        return Err("Recruits unavailable");
    };
    let id = mobs
        .by_uuid(world, &selected)
        .ok_or("Select a loaded patrol leader")?;
    let body = sender.body().ok_or("Player position unavailable")?;
    let min = body.min.map(|v| v - 64.0);
    let max = body.max.map(|v| v + 64.0);
    if !entities
        .entities_matching(world, min, max, -1, 0)
        .contains(&id)
    {
        return Err("Patrol leader must be within 64 blocks");
    }
    entities
        .with_entity(world, id, |mob| {
            let mut state = ai::state(mob).ok_or("Select a patrol leader")?;
            if state.class != Class::PatrolLeader
                || state.owner != Some(owner)
                || mob.flags() & ENTITY_ALIVE == 0
                || state.original_villager.is_some()
            {
                return Err("Select your own living patrol leader");
            }
            let at = mob.view().ok_or("Leader position unavailable")?.position;
            state.route = match route {
                Some(route) => Some(
                    ActiveRoute::new(route.points.clone(), at)
                        .ok_or("Route must have valid waypoints")?,
                ),
                None => None,
            };
            state.move_target = None;
            state.formation = None;
            state.target_order = None;
            state.order = if state.route.is_some() {
                Order::Wander
            } else {
                Order::Hold
            };
            state.anchor = at;
            if !mobs.set_state(mob, &state.encode()) {
                return Err("Could not update leader");
            }
            let _ = ai.set_target(world, mob, None);
            ai.stop(mob);
            Ok(())
        })
        .unwrap_or(Err("Patrol leader is unavailable"))
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "fixture assertions")]
mod tests {
    use super::*;

    #[test]
    fn owner_scoped_route_edits_roundtrip_with_order_and_waits() {
        let mut routes = Routes::default();
        let owner = [1; 16];
        let other = [2; 16];
        assert!(routes.create(owner, "north"));
        assert!(routes.create(other, "north"));
        assert!(!routes.create(owner, "north"));
        assert!(!routes.rename(owner, "north", ""));
        let route = routes.get_mut(owner, "north").unwrap();
        let point = Waypoint {
            position: [1, 64, 2],
            wait: 4,
        };
        for _ in 0..MAX_POINTS {
            assert!(route.add(point.clone()));
        }
        assert!(!route.add(point.clone()));
        assert!(route.edit(
            1,
            Waypoint {
                position: [3, 65, 4],
                wait: 9
            }
        ));
        assert!(route.remove(0));
        assert!(!route.remove(MAX_POINTS));
        assert!(routes.rename(owner, "north", "east"));
        let restored: Routes =
            serde_json::from_slice(&serde_json::to_vec(&routes).unwrap()).unwrap();
        assert_eq!(restored.get(owner, "east").unwrap().points[0].wait, 9);
        assert!(restored.get(other, "north").unwrap().points.is_empty());
        assert!(routes.delete(owner, "east"));
        assert!(routes.get(other, "north").is_some());
    }

    #[test]
    fn active_route_starts_nearest_waits_and_cycles_across_reload() {
        let points = vec![
            Waypoint {
                position: [0, 64, 0],
                wait: 0,
            },
            Waypoint {
                position: [20, 64, 0],
                wait: 2,
            },
        ];
        let mut leader = Recruit::new(Class::PatrolLeader, [19., 64., 0.]);
        assert!(leader.hire([1; 16], [19., 64., 0.]));
        leader.order = Order::Wander;
        leader.route = ActiveRoute::new(points, leader.anchor);
        let route = leader.route.as_mut().unwrap();
        assert_eq!(route.index, 1);
        route.arrive();
        assert_eq!(route.remaining, 2);
        let mut leader = Recruit::decode(&leader.encode()).unwrap();
        let route = leader.route.as_mut().unwrap();
        route.arrive();
        assert_eq!(route.remaining, 1);
        route.arrive();
        assert_eq!(route.index, 0);
        route.arrive();
        assert_eq!(route.index, 1);
        leader.cycle_order([19., 64., 0.]);
        assert!(leader.route.is_none());
    }
}
