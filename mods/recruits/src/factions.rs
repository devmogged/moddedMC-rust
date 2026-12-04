//! Save-global faction membership; IDs and player UUIDs remain stable across restarts.
use moddedmc_api::{
    Command, InterfaceUnavailable, RegistrationError, Registry,
    commands::{Argument, Commands, Node},
    content::World,
    entities::Entity,
    player_transactions::{self, SlotEdit},
    saved_data::{self, Key, SavedData},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    sync::{Mutex, OnceLock},
};

type PlayerId = [u8; 16];
const BASE: u64 = 2000;
static DATA: OnceLock<SavedData> = OnceLock::new();
static KEY: OnceLock<Key> = OnceLock::new();
// Commands may arrive on different threads. Serialize all read/modify/write operations.
static EDIT: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub uuid: PlayerId,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Faction {
    pub id: String,
    pub display_name: String,
    pub leader: PlayerId,
    pub members: Vec<Member>,
    pub invitations: Vec<PlayerId>,
    pub requests: Vec<Member>,
    pub unit_color: u8,
    pub team_color: u8,
    pub banner: Vec<u8>,
    pub max_npcs_per_player: Option<u32>,
}

#[derive(Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Factions {
    pub teams: BTreeMap<String, Faction>,
}

impl Factions {
    pub fn team_of(&self, player: PlayerId) -> Option<&str> {
        self.teams
            .values()
            .find(|team| team.members.iter().any(|member| member.uuid == player))
            .map(|team| team.id.as_str())
    }

    fn create(&mut self, id: &str, member: Member) -> Result<(), &'static str> {
        if id.is_empty()
            || id.len() > 32
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Err("Faction ID must contain 1–32 letters, digits, underscores or hyphens");
        }
        if self.team_of(member.uuid).is_some() || self.teams.contains_key(id) {
            return Err("You already have a faction or that ID is taken");
        }
        let leader = member.uuid;
        self.teams.insert(
            id.to_owned(),
            Faction {
                id: id.to_owned(),
                display_name: id.to_owned(),
                leader,
                members: vec![member],
                invitations: vec![],
                requests: vec![],
                unit_color: 0,
                team_color: 15,
                banner: vec![],
                max_npcs_per_player: None,
            },
        );
        self.clear_pending(leader);
        Ok(())
    }

    fn clear_pending(&mut self, player: PlayerId) {
        for team in self.teams.values_mut() {
            team.invitations.retain(|uuid| *uuid != player);
            team.requests.retain(|member| member.uuid != player);
        }
    }

    fn leader_team(&self, player: PlayerId) -> Result<String, &'static str> {
        let id = self.team_of(player).ok_or("You have no faction")?;
        if self.teams[id].leader != player {
            return Err("Only the faction leader may do this");
        }
        Ok(id.to_owned())
    }

    fn add(&mut self, id: &str, member: Member, max: u32) -> Result<(), &'static str> {
        if self.team_of(member.uuid).is_some() {
            return Err("Player already belongs to a faction");
        }
        let team = self.teams.get_mut(id).ok_or("Unknown faction")?;
        if max != 0 && team.members.len() >= max as usize {
            return Err("Faction is full");
        }
        let uuid = member.uuid;
        team.members.push(member);
        self.clear_pending(uuid);
        Ok(())
    }

    fn join(&mut self, id: &str, member: Member, max: u32) -> Result<&'static str, &'static str> {
        if self.team_of(member.uuid).is_some() {
            return Err("You already belong to a faction");
        }
        let team = self.teams.get_mut(id).ok_or("Unknown faction")?;
        if max != 0 && team.members.len() >= max as usize {
            return Err("Faction is full");
        }
        if team.invitations.contains(&member.uuid) {
            self.add(id, member, max)?;
            Ok("Joined faction")
        } else {
            if !team
                .requests
                .iter()
                .any(|request| request.uuid == member.uuid)
            {
                team.requests.push(member);
            }
            Ok("Join request sent; a leader must approve it")
        }
    }

    fn invite(
        &mut self,
        leader: PlayerId,
        member: Member,
        max: u32,
    ) -> Result<&'static str, &'static str> {
        let id = self.leader_team(leader)?;
        if self.team_of(member.uuid).is_some() {
            return Err("Player already belongs to a faction");
        }
        let team = &mut self.teams.get_mut(&id).ok_or("Unknown faction")?;
        if max != 0 && team.members.len() >= max as usize {
            return Err("Faction is full");
        }
        if team
            .requests
            .iter()
            .any(|request| request.uuid == member.uuid)
        {
            self.add(&id, member, max)?;
            Ok("Join request approved")
        } else {
            if !team.invitations.contains(&member.uuid) {
                team.invitations.push(member.uuid);
            }
            Ok("Invitation sent")
        }
    }

    fn leave(&mut self, player: PlayerId) -> Result<(), &'static str> {
        let id = self
            .team_of(player)
            .ok_or("You have no faction")?
            .to_owned();
        if self.teams[&id].leader == player {
            self.teams.remove(&id);
        } else if let Some(team) = self.teams.get_mut(&id) {
            team.members.retain(|member| member.uuid != player);
        }
        Ok(())
    }

    fn manage(&mut self, leader: PlayerId, name: &str, promote: bool) -> Result<(), &'static str> {
        let id = self.leader_team(leader)?;
        let team = self.teams.get_mut(&id).ok_or("Unknown faction")?;
        let member = team
            .members
            .iter()
            .find(|member| member.name.eq_ignore_ascii_case(name))
            .ok_or("Player is not a faction member")?
            .uuid;
        if member == leader {
            return Err("Cannot manage yourself; use leave");
        }
        if promote {
            team.leader = member;
        } else {
            team.members.retain(|entry| entry.uuid != member);
        }
        Ok(())
    }
}

pub(crate) fn initialize() -> Result<(), InterfaceUnavailable> {
    let _ = DATA.set(saved_data::require()?);
    player_transactions::require()?.require_archive_compare()?;
    Ok(())
}

pub(crate) fn register(
    reg: &mut Registry<'_>,
    commands: Commands,
) -> Result<(), RegistrationError> {
    let data = DATA.get().ok_or(RegistrationError::InvalidDefinition)?;
    let key = data.register(reg, "factions")?;
    let _ = KEY.set(key);
    let mut nodes = Vec::new();
    for (index, (name, arg)) in [
        ("create", Some(("faction", Argument::String))),
        ("join", Some(("faction", Argument::String))),
        ("invite", Some(("player", Argument::Player))),
        ("leave", None),
        ("kick", Some(("member", Argument::String))),
        ("promote", Some(("member", Argument::String))),
        ("list", None),
        ("status", None),
    ]
    .into_iter()
    .enumerate()
    {
        let tag = BASE + index as u64;
        let parent = nodes.len() as u32;
        nodes.push(Node {
            parent: None,
            name,
            argument: Argument::Literal,
            tag: arg.is_none().then_some(tag),
        });
        if let Some((name, argument)) = arg {
            nodes.push(Node {
                parent: Some(parent),
                name,
                argument,
                tag: Some(tag),
            });
        }
    }
    commands.add(
        reg,
        "recruits-faction",
        "Manage Recruits factions",
        0,
        &nodes,
    )
}

fn decode(raw: Option<&[u8]>) -> Result<Factions, &'static str> {
    match raw {
        None => Ok(Factions::default()),
        Some(raw) => serde_json::from_slice(raw).map_err(|_| "Faction data is unreadable"),
    }
}

pub fn load(world: World<'_>) -> Option<Factions> {
    decode(DATA.get()?.read(&world, *KEY.get()?).as_deref()).ok()
}

/// Stable faction ID for claims and other Recruits systems.
pub fn faction_of(world: World<'_>, player: PlayerId) -> Option<String> {
    load(world)?.team_of(player).map(str::to_owned)
}

fn pay_and_save(
    world: World<'_>,
    player: Entity<'_>,
    price: u32,
    old: Option<&[u8]>,
    new: &[u8],
) -> Result<(), &'static str> {
    let data = DATA.get().ok_or("Faction storage unavailable")?;
    let key = *KEY.get().ok_or("Faction storage unavailable")?;
    if price == 0 || crate::MOBS.get().and_then(|m| m.game_mode(player)) == Some(1) {
        return data
            .write(&world, key, new)
            .then_some(())
            .ok_or("Could not save faction");
    }
    let mut remaining = price;
    let currency = crate::units::hire_currency();
    let mut changes = Vec::new();
    for slot in (0..36).chain(std::iter::once(40)) {
        let Some(raw) = player.player_inventory_stack(slot) else {
            continue;
        };
        if crate::model::item_id(&raw).as_deref() != Some(currency) {
            continue;
        }
        let mut nbt: BTreeMap<String, fastnbt::Value> =
            fastnbt::from_bytes(&raw).map_err(|_| "Invalid currency stack")?;
        let Some(fastnbt::Value::Int(count)) = nbt.get_mut("count") else {
            continue;
        };
        if *count <= 0 {
            continue;
        }
        let debit = remaining.min(*count as u32);
        *count -= debit as i32;
        let replacement = if *count == 0 {
            Vec::new()
        } else {
            fastnbt::to_bytes(&nbt).map_err(|_| "Invalid currency stack")?
        };
        changes.push((slot, raw, replacement));
        remaining -= debit;
        if remaining == 0 {
            break;
        }
    }
    if remaining != 0 {
        return Err("Not enough faction creation currency");
    }
    let slots: Vec<_> = changes
        .iter()
        .map(|(slot, old, new)| SlotEdit {
            slot: *slot,
            expected: old,
            replacement: new,
        })
        .collect();
    let tx = player_transactions::require().map_err(|_| "Inventory transactions unavailable")?;
    tx.compare_archive(world, player, &slots, key, old, new)
        .then_some(())
        .ok_or("Faction creation transaction failed")
}

pub(crate) fn command(tag: u64, cmd: Command<'_>, commands: Commands) -> i32 {
    let (Some(player), Some(mobs)) = (cmd.player.as_ref(), crate::MOBS.get()) else {
        cmd.reply("Faction commands require an online player");
        return 0;
    };
    let arg = commands
        .string(&cmd, "faction")
        .or_else(|| commands.string(&cmd, "member"));
    let mut target = None;
    if tag == BASE + 2 {
        if !commands.select(&cmd, "player", Argument::Player, |_, entity, name| {
            target = mobs.uuid(entity).map(|uuid| Member {
                uuid,
                name: name.to_owned(),
            });
        }) {
            return 0;
        }
    }
    let result = player
        .with_entity_context(|world, entity| -> Result<String, &'static str> {
            let _guard = EDIT.lock().map_err(|_| "Faction storage unavailable")?;
            let data = DATA.get().ok_or("Faction storage unavailable")?;
            let key = *KEY.get().ok_or("Faction storage unavailable")?;
            let raw = data.read(&world, key);
            let mut state = decode(raw.as_deref())?;
            let uuid = mobs.uuid(entity).ok_or("Could not resolve player UUID")?;
            let member = Member {
                uuid,
                name: player.name().to_owned(),
            };
            let rules = crate::config::faction_rules();
            let mut price = 0;
            let message = match tag - BASE {
                0 => {
                    state.create(arg.as_deref().ok_or("Missing faction ID")?, member)?;
                    price = rules.creation_cost;
                    "Faction created"
                }
                1 => state.join(
                    arg.as_deref().ok_or("Missing faction ID")?,
                    member,
                    rules.max_players,
                )?,
                2 => {
                    if !rules.manage {
                        return Err("Faction management is disabled");
                    }
                    state.invite(uuid, target.ok_or("Player unavailable")?, rules.max_players)?
                }
                3 => {
                    state.leave(uuid)?;
                    "Left faction"
                }
                4 | 5 => {
                    if !rules.manage {
                        return Err("Faction management is disabled");
                    }
                    state.manage(
                        uuid,
                        arg.as_deref().ok_or("Missing member name")?,
                        tag == BASE + 5,
                    )?;
                    "Faction membership updated"
                }
                6 => {
                    return Ok(if state.teams.is_empty() {
                        "No factions".to_owned()
                    } else {
                        state.teams.keys().cloned().collect::<Vec<_>>().join(", ")
                    });
                }
                7 => {
                    let id = state.team_of(uuid).ok_or("You have no faction")?;
                    let team = &state.teams[id];
                    return Ok(format!(
                        "{}: members [{}]; requests [{}]",
                        team.display_name,
                        team.members
                            .iter()
                            .map(|member| member.name.as_str())
                            .collect::<Vec<_>>()
                            .join(", "),
                        team.requests
                            .iter()
                            .map(|member| member.name.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                }
                _ => return Err("Unknown faction command"),
            };
            let new = serde_json::to_vec(&state).map_err(|_| "Could not encode faction data")?;
            pay_and_save(world, entity, price, raw.as_deref(), &new)?;
            Ok(message.to_owned())
        })
        .unwrap_or(Err("Player world unavailable"));
    match result {
        Ok(message) => {
            cmd.reply(&message);
            1
        }
        Err(error) => {
            cmd.reply(error);
            0
        }
    }
}

pub(crate) fn handles(tag: u64) -> bool {
    (BASE..BASE + 100).contains(&tag)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn member(n: u8) -> Member {
        Member {
            uuid: [n; 16],
            name: format!("player{n}"),
        }
    }
    #[test]
    fn membership_requires_consent_and_leader_permission_and_survives_save() {
        let mut state = Factions::default();
        state.create("red", member(1)).unwrap();
        assert!(state.create("red", member(2)).is_err());
        assert_eq!(
            state.join("red", member(2), 2),
            Ok("Join request sent; a leader must approve it")
        );
        assert!(state.invite([3; 16], member(2), 2).is_err());
        state.invite([1; 16], member(2), 2).unwrap();
        assert_eq!(state.team_of([2; 16]), Some("red"));
        assert!(state.join("red", member(3), 2).is_err());
        state.manage([1; 16], "player2", true).unwrap();
        state.leave([1; 16]).unwrap();
        state.invite([2; 16], member(3), 2).unwrap();
        state.join("red", member(3), 2).unwrap();
        state.manage([2; 16], "player3", false).unwrap();
        assert_eq!(
            decode(Some(&serde_json::to_vec(&state).unwrap())).unwrap(),
            state
        );
        state.leave([2; 16]).unwrap();
        assert!(state.teams.is_empty());
    }
}
