//! Named owner groups and merge redirects for stock-client commands.
use std::sync::{Mutex, OnceLock, PoisonError};

use moddedmc_api::{
    Command, InterfaceUnavailable, RegistrationError, Registry,
    commands::{Argument, Commands, Node},
    content::World,
    entities::{ENTITY_ALIVE, Entity},
    saved_data::{self, Key, SavedData},
};
use serde::{Deserialize, Serialize};

use crate::{ENTITIES, MOBS, ai, model::Recruit, units};

type Id = [u8; 16];
const FIRST: u64 = 1220;
const MAX_GROUPS: usize = 64;
const MAX_ALIASES: usize = 1024;
static SAVED: OnceLock<SavedData> = OnceLock::new();
static KEY: OnceLock<Key> = OnceLock::new();
static EDIT: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Selection {
    pub(crate) id: Id,
    aliases: Vec<Id>,
    pub(crate) color: Option<u8>,
}

impl Selection {
    pub(crate) fn banner(owner: Id, color: u8) -> Self {
        Self {
            id: units::set_group(owner, color),
            aliases: Vec::new(),
            color: Some(color),
        }
    }

    fn named(group: &Group) -> Self {
        Self {
            id: group.id,
            aliases: group.aliases.clone(),
            color: None,
        }
    }

    pub(crate) fn contains(&self, id: Id) -> bool {
        self.id == id || self.aliases.contains(&id)
    }

    pub(crate) fn matches(&self, state: &Recruit, owner: Id) -> bool {
        state.owner == Some(owner) && state.group.is_some_and(|id| self.contains(id))
    }

    pub(crate) fn assign(&self, state: &mut Recruit, owner: Id) -> bool {
        if state.owner != Some(owner) {
            return false;
        }
        state.group = Some(self.id);
        state.color = self.color.unwrap_or(0);
        true
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Group {
    owner: Id,
    id: Id,
    name: String,
    aliases: Vec<Id>,
}

#[derive(Default, Serialize, Deserialize)]
struct Groups {
    next: u64,
    groups: Vec<Group>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    centers: Vec<FormationCenter>,
}

#[derive(Serialize, Deserialize)]
struct FormationCenter {
    owner: Id,
    dimension: String,
    position: [f64; 3],
}

fn banner(name: &str) -> Option<u8> {
    units::banner_color(&format!("minecraft:{name}_banner"))
}

fn valid_name(name: &str) -> bool {
    !name.trim().is_empty()
        && name.len() <= 48
        && !name.chars().any(char::is_control)
        && banner(name).is_none()
}

impl Groups {
    fn get(&self, owner: Id, name: &str) -> Option<&Group> {
        self.groups
            .iter()
            .find(|g| g.owner == owner && g.name == name)
    }

    fn index(&self, owner: Id, name: &str) -> Option<usize> {
        self.groups
            .iter()
            .position(|g| g.owner == owner && g.name == name)
    }

    fn create(&mut self, owner: Id, name: &str) -> Option<Selection> {
        if !valid_name(name)
            || self.get(owner, name).is_some()
            || self.groups.iter().filter(|g| g.owner == owner).count() >= MAX_GROUPS
        {
            return None;
        }
        // Keep the stable ID distinct from this owner's banner and default groups.
        let id = loop {
            self.next = self.next.checked_add(1)?;
            let mut id = owner;
            for (byte, counter) in id.iter_mut().zip(self.next.to_le_bytes()) {
                *byte ^= counter;
            }
            id[14] ^= 0x5C;
            if !self
                .groups
                .iter()
                .any(|g| g.id == id || g.aliases.contains(&id))
            {
                break id;
            }
        };
        let group = Group {
            owner,
            id,
            name: name.to_owned(),
            aliases: Vec::new(),
        };
        let selection = Selection::named(&group);
        self.groups.push(group);
        Some(selection)
    }

    fn rename(&mut self, owner: Id, name: &str, new: &str) -> bool {
        if !valid_name(new) || self.get(owner, new).is_some() {
            return false;
        }
        let Some(index) = self.index(owner, name) else {
            return false;
        };
        self.groups[index].name = new.to_owned();
        true
    }

    fn merge(&mut self, owner: Id, source: &str, destination: &str) -> Option<Selection> {
        let from = self.index(owner, source)?;
        let to = self.index(owner, destination)?;
        if from == to
            || self.groups[from].aliases.len() + self.groups[to].aliases.len() >= MAX_ALIASES
        {
            return None;
        }
        let old = self.groups.remove(from);
        let target = &mut self.groups[if from < to { to - 1 } else { to }];
        target.aliases.push(old.id);
        target.aliases.extend(old.aliases);
        Some(Selection::named(target))
    }
}

pub(crate) fn initialize() -> Result<(), InterfaceUnavailable> {
    let _ = SAVED.set(saved_data::require()?);
    Ok(())
}

fn load(world: World<'_>) -> Option<Groups> {
    let (saved, key) = (SAVED.get()?, KEY.get()?);
    match saved.read(&world, *key) {
        Some(bytes) => serde_json::from_slice(&bytes).ok(),
        None => Some(Groups::default()),
    }
}

fn save(world: World<'_>, groups: &Groups) -> bool {
    let (Some(saved), Some(key), Ok(bytes)) = (SAVED.get(), KEY.get(), serde_json::to_vec(groups))
    else {
        return false;
    };
    saved.write(&world, *key, &bytes)
}

pub(crate) fn formation_center(world: World<'_>, owner: Id) -> Option<[f64; 3]> {
    let dimension = world.dimension_id()?;
    load(world)?
        .centers
        .into_iter()
        .find(|center| center.owner == owner && center.dimension == dimension)
        .map(|center| center.position)
}

pub(crate) fn save_formation_center(world: World<'_>, owner: Id, position: [f64; 3]) -> bool {
    let _edit = EDIT.lock().unwrap_or_else(PoisonError::into_inner);
    let (Some(dimension), Some(mut groups)) = (world.dimension_id(), load(world)) else {
        return false;
    };
    if let Some(center) = groups
        .centers
        .iter_mut()
        .find(|center| center.owner == owner && center.dimension == dimension)
    {
        if center.position == position {
            return true;
        }
        center.position = position;
    } else {
        groups.centers.push(FormationCenter {
            owner,
            dimension: dimension.to_owned(),
            position,
        });
    }
    save(world, &groups)
}

pub(crate) fn resolve(world: World<'_>, owner: Id, name: &str) -> Option<Selection> {
    if let Some(color) = banner(name) {
        return Some(Selection::banner(owner, color));
    }
    Some(Selection::named(load(world)?.get(owner, name)?))
}

pub(crate) fn resolve_id(world: World<'_>, owner: Id, id: Id) -> Selection {
    load(world)
        .and_then(|groups| {
            groups
                .groups
                .iter()
                .find(|g| g.owner == owner && (g.id == id || g.aliases.contains(&id)))
                .map(Selection::named)
        })
        .unwrap_or(Selection {
            id,
            aliases: Vec::new(),
            color: None,
        })
}

pub(crate) fn register(
    reg: &mut Registry<'_>,
    nodes: &mut Vec<Node<'static>>,
) -> Result<(), RegistrationError> {
    let saved = SAVED.get().ok_or(RegistrationError::InvalidDefinition)?;
    let _ = KEY.set(saved.register(reg, "named_groups")?);
    let root = nodes.len() as u32;
    nodes.push(Node {
        parent: None,
        name: "groups",
        argument: Argument::Literal,
        tag: None,
    });
    for (index, (name, args)) in [
        ("list", &[][..]),
        ("create", &["name"][..]),
        ("rename", &["name", "new_name"][..]),
        ("split", &["name", "new_name"][..]),
        ("merge", &["name", "new_name"][..]),
        ("assign", &["name", "recruit"][..]),
    ]
    .into_iter()
    .enumerate()
    {
        let tag = FIRST + index as u64;
        let mut parent = nodes.len() as u32;
        nodes.push(Node {
            parent: Some(root),
            name,
            argument: Argument::Literal,
            tag: args.is_empty().then_some(tag),
        });
        for (i, &name) in args.iter().enumerate() {
            let next = nodes.len() as u32;
            nodes.push(Node {
                parent: Some(parent),
                name,
                argument: if name == "recruit" {
                    Argument::Entity
                } else {
                    Argument::String
                },
                tag: (i + 1 == args.len()).then_some(tag),
            });
            parent = next;
        }
    }
    Ok(())
}

pub(crate) fn handles(tag: u64) -> bool {
    (FIRST..FIRST + 6).contains(&tag)
}

fn members(
    world: World<'_>,
    sender: Entity<'_>,
    owner: Id,
    selection: &Selection,
) -> Option<Vec<(Id, i32)>> {
    let (mobs, entities, body) = (MOBS.get()?, ENTITIES.get()?, sender.body()?);
    let mut members = Vec::new();
    for id in entities.entities_matching(
        world,
        body.min.map(|v| v - 100.),
        body.max.map(|v| v + 100.),
        -1,
        0,
    ) {
        if let Some(uuid) = entities
            .with_entity(world, id, |mob| {
                let state = ai::state(mob)?;
                if mob.flags() & ENTITY_ALIVE == 0 || !selection.matches(&state, owner) {
                    return None;
                }
                mobs.uuid(mob)
            })
            .flatten()
        {
            members.push((uuid, id));
        }
    }
    members.sort_unstable();
    Some(members)
}

fn move_members(
    world: World<'_>,
    owner: Id,
    source: &Selection,
    destination: &Selection,
    members: impl Iterator<Item = (Id, i32)>,
) -> usize {
    let (Some(mobs), Some(entities)) = (MOBS.get(), ENTITIES.get()) else {
        return 0;
    };
    members
        .filter(|(uuid, id)| {
            entities
                .with_entity(world, *id, |mob| {
                    let Some(mut state) = ai::state(mob) else {
                        return false;
                    };
                    mobs.uuid(mob) == Some(*uuid)
                        && mob.flags() & ENTITY_ALIVE != 0
                        && source.matches(&state, owner)
                        && destination.assign(&mut state, owner)
                        && mobs.set_state(mob, &state.encode())
                })
                .unwrap_or(false)
        })
        .count()
}

fn split_members(members: Vec<(Id, i32)>) -> Vec<(Id, i32)> {
    members.into_iter().step_by(2).collect()
}

fn assign_one(
    world: World<'_>,
    sender: Entity<'_>,
    owner: Id,
    selected: Id,
    group: &Selection,
) -> bool {
    let (Some(mobs), Some(entities), Some(body)) = (MOBS.get(), ENTITIES.get(), sender.body())
    else {
        return false;
    };
    let Some(id) = mobs.by_uuid(world, &selected) else {
        return false;
    };
    if !entities
        .entities_matching(
            world,
            body.min.map(|v| v - 100.),
            body.max.map(|v| v + 100.),
            -1,
            0,
        )
        .contains(&id)
    {
        return false;
    }
    entities
        .with_entity(world, id, |mob| {
            let Some(mut state) = ai::state(mob) else {
                return false;
            };
            mobs.uuid(mob) == Some(selected)
                && mob.flags() & ENTITY_ALIVE != 0
                && group.assign(&mut state, owner)
                && mobs.set_state(mob, &state.encode())
        })
        .unwrap_or(false)
}

pub(crate) fn command(tag: u64, command: Command<'_>, commands: Commands) -> i32 {
    let (Some(player), Some(mobs)) = (command.player, MOBS.get()) else {
        return 0;
    };
    let name = commands.string(&command, "name").unwrap_or_default();
    let new = commands.string(&command, "new_name").unwrap_or_default();
    let mut selected = None;
    if tag == FIRST + 5
        && !commands.select(&command, "recruit", Argument::Entity, |_, entity, _| {
            selected = mobs.uuid(entity);
        })
    {
        return 0;
    }
    let _lock = EDIT.lock().unwrap_or_else(PoisonError::into_inner);
    let result = player
        .with_entity_context(|world, sender| {
            let owner = mobs.uuid(sender)?;
            if tag == FIRST + 5 {
                let Some(group) = resolve(world, owner, &name) else {
                    return Some(Err("Unknown owned group or banner color"));
                };
                return Some(if assign_one(world, sender, owner, selected?, &group) {
                    command.reply("Recruit assigned to group");
                    Ok(())
                } else {
                    Err("Select your own nearby living recruit")
                });
            }
            let Some(mut groups) = load(world) else {
                return Some(Err("Saved groups are unreadable"));
            };
            let mut changed = None;
            match tag - FIRST {
                0 => {
                    let names: Vec<_> = groups
                        .groups
                        .iter()
                        .filter(|g| g.owner == owner)
                        .map(|g| g.name.as_str())
                        .collect();
                    command.reply(&format!("Named groups: {}", names.join(", ")));
                    return Some(Ok(()));
                }
                1 => {
                    if groups.create(owner, &name).is_none() {
                        return Some(Err("Invalid or duplicate group name"));
                    }
                }
                2 => {
                    if !groups.rename(owner, &name, &new) {
                        return Some(Err("Unknown group or invalid new name"));
                    }
                }
                3 => {
                    let Some(source) = groups.get(owner, &name).map(Selection::named) else {
                        return Some(Err("Unknown owned group"));
                    };
                    let list = members(world, sender, owner, &source)?;
                    if list.len() < 2 {
                        return Some(Err(
                            "Split requires at least two nearby loaded group members",
                        ));
                    }
                    let Some(destination) = groups.create(owner, &new) else {
                        return Some(Err("Invalid or duplicate new group name"));
                    };
                    changed = Some((source, destination, split_members(list)));
                }
                4 => {
                    let Some(source) = groups.get(owner, &name).map(Selection::named) else {
                        return Some(Err("Unknown owned group"));
                    };
                    let list = members(world, sender, owner, &source)?;
                    let Some(destination) = groups.merge(owner, &name, &new) else {
                        return Some(Err("Cannot merge these groups"));
                    };
                    changed = Some((source, destination, list));
                }
                _ => return None,
            }
            if !save(world, &groups) {
                return Some(Err("Could not save groups"));
            }
            if let Some((source, destination, list)) = changed {
                let count = list.len();
                let updated = move_members(world, owner, &source, &destination, list.into_iter());
                command.reply(&format!("Updated {updated}/{count} loaded group members"));
            }
            command.reply("Groups saved");
            Some(Ok(()))
        })
        .flatten();
    match result {
        Some(Ok(())) => 1,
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
    use crate::model::Class;

    #[test]
    fn named_groups_keep_ids_on_rename_and_redirect_merged_members() {
        let mut groups = Groups::default();
        let owner = [1; 16];
        let other = [2; 16];
        let north = groups.create(owner, "north").unwrap();
        let east = groups.create(owner, "east").unwrap();
        let foreign = groups.create(other, "north").unwrap();
        assert_ne!(north.id, foreign.id);
        assert!(groups.create(owner, "red").is_none());
        assert!(groups.rename(owner, "north", "west"));
        assert_eq!(groups.get(owner, "west").unwrap().id, north.id);
        assert!(groups.merge(other, "west", "east").is_none());
        let merged = groups.merge(owner, "west", "east").unwrap();
        assert_eq!(merged.id, east.id);
        let restored: Groups =
            serde_json::from_slice(&serde_json::to_vec(&groups).unwrap()).unwrap();
        let selection = Selection::named(restored.get(owner, "east").unwrap());
        let mut state = Recruit::new(Class::Recruit, [0.; 3]);
        assert!(state.hire(owner, [0.; 3]));
        assert!(north.assign(&mut state, owner));
        assert!(selection.matches(&state, owner));
        assert!(!selection.matches(&state, other));
        assert!(selection.assign(&mut state, owner));
        assert_eq!(state.group, Some(east.id));
    }

    #[test]
    fn split_moves_alternating_sorted_members() {
        let members = vec![
            ([1; 16], 10),
            ([2; 16], 11),
            ([3; 16], 12),
            ([4; 16], 13),
            ([5; 16], 14),
        ];
        assert_eq!(
            split_members(members),
            vec![([1; 16], 10), ([3; 16], 12), ([5; 16], 14)]
        );
    }
}
