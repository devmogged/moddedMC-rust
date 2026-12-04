//! Owner-scoped authored routes, stored on the server for the chat fallback.
use std::sync::{Mutex, OnceLock};

use moddedmc_api::{
    Command, InterfaceUnavailable, RegistrationError, Registry,
    commands::{Argument, Commands, Node},
    saved_data::{self, Key, SavedData},
};
use serde::{Deserialize, Serialize};

use crate::MOBS;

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
    (FIRST..FIRST + 8).contains(&tag)
}

pub(crate) fn command(tag: u64, command: Command<'_>, commands: Commands) -> i32 {
    let (Some(player), Some(mobs), Some(saved), Some(key)) =
        (command.player, MOBS.get(), SAVED.get(), KEY.get())
    else {
        return 0;
    };
    let name = commands.string(&command, "name").unwrap_or_default();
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
            if !matches!(tag - FIRST, 0 | 4) {
                command.reply("Route saved");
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
}
