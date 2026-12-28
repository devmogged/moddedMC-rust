//! Save-global faction membership; IDs and player UUIDs remain stable across restarts.
use moddedmc_api::{
    Command, InterfaceUnavailable, Menu, MenuButton, Player, RegistrationError, Registry,
    commands::{Argument, Commands, Node},
    content::World,
    entities::Entity,
    player_damage::{self, DamageSource},
    player_transactions::{self, SlotEdit},
    saved_data::{self, Key, SavedData},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Mutex, OnceLock},
};

type PlayerId = [u8; 16];
const BASE: u64 = 3000;
const SCREEN: u64 = BASE + 21;
// +22 is the menu-only join approval. Keep both existing action tags stable.
const EMBARGO_FACTION: u64 = 23;
const MENU: &str = "recruits:faction/";
static DATA: OnceLock<SavedData> = OnceLock::new();
static KEY: OnceLock<Key> = OnceLock::new();
static SCOREBOARD: OnceLock<moddedmc_api::scoreboard::Scoreboard> = OnceLock::new();
static TEAM_OPTIONS_APPLIED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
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
    #[serde(default)]
    pub friendly_fire: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Relation {
    #[default]
    Neutral,
    Ally,
    Enemy,
}

impl Relation {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "neutral" => Some(Self::Neutral),
            "ally" => Some(Self::Ally),
            "enemy" => Some(Self::Enemy),
            _ => None,
        }
    }
}

#[derive(Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Factions {
    pub teams: BTreeMap<String, Faction>,
    /// Deletions are retried against the native scoreboard after saving.
    #[serde(default)]
    retired_teams: BTreeSet<String>,
    #[serde(default)]
    pub relations: BTreeMap<String, BTreeMap<String, Relation>>,
    #[serde(default)]
    pub treaties: BTreeMap<String, u64>,
    #[serde(default)]
    pub treaty_offers: BTreeMap<String, BTreeMap<String, u32>>,
    #[serde(default)]
    pub embargoes: BTreeMap<String, Vec<PlayerId>>,
}

impl Factions {
    pub(crate) fn recruit_team<'a>(
        &'a self,
        recruit: &'a crate::model::Recruit,
    ) -> Option<&'a str> {
        if let Some(owner) = recruit.owner {
            self.team_of(owner)
        } else {
            recruit
                .retained_faction
                .as_deref()
                .filter(|id| self.teams.contains_key(*id))
        }
    }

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
        if self.retired_teams.contains(id) {
            return Err("Previous faction deletion awaits a scoreboard checkpoint");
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
                friendly_fire: false,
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

    fn validate_action_faction(
        &self,
        player: PlayerId,
        expected: Option<&str>,
    ) -> Result<(), &'static str> {
        if let Some(expected) = expected
            && self.team_of(player) != Some(expected)
        {
            return Err("Your faction has changed");
        }
        Ok(())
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
        let team = self.teams.get_mut(&id).ok_or("Unknown faction")?;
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
            self.retired_teams.insert(id.clone());
            self.relations.remove(&id);
            self.relations.values_mut().for_each(|relations| {
                relations.remove(&id);
            });
            self.treaty_offers.remove(&id);
            self.treaty_offers.values_mut().for_each(|offers| {
                offers.remove(&id);
            });
            self.treaties
                .retain(|key, _| !key.split('|').any(|part| part == id));
            self.embargoes.remove(&id);
        } else if let Some(team) = self.teams.get_mut(&id) {
            team.members.retain(|member| member.uuid != player);
        }
        Ok(())
    }

    fn manage(&mut self, leader: PlayerId, name: &str, promote: bool) -> Result<(), &'static str> {
        let id = self.leader_team(leader)?;
        let member = self.teams[&id]
            .members
            .iter()
            .find(|member| member.name.eq_ignore_ascii_case(name))
            .ok_or("Player is not a faction member")?
            .uuid;
        self.manage_by_id(leader, member, promote)
    }

    fn manage_by_id(
        &mut self,
        leader: PlayerId,
        member: PlayerId,
        promote: bool,
    ) -> Result<(), &'static str> {
        if member == leader {
            return Err("Cannot manage yourself; use leave");
        }
        let id = self.leader_team(leader)?;
        let team = self.teams.get_mut(&id).ok_or("Unknown faction")?;
        if !team.members.iter().any(|entry| entry.uuid == member) {
            return Err("Player is not a faction member");
        }
        if promote {
            team.leader = member;
        } else {
            team.members.retain(|entry| entry.uuid != member);
        }
        Ok(())
    }

    pub fn relation(&self, from: &str, to: &str) -> Relation {
        self.relations
            .get(from)
            .and_then(|relations| relations.get(to))
            .copied()
            .unwrap_or_default()
    }

    fn pair(&self, leader: PlayerId, other: &str) -> Result<String, &'static str> {
        let id = self.leader_team(leader)?;
        if id == other || !self.teams.contains_key(other) {
            return Err("Choose a different existing faction");
        }
        Ok(id)
    }

    fn set_relation(
        &mut self,
        leader: PlayerId,
        other: &str,
        relation: Relation,
    ) -> Result<(), &'static str> {
        let id = self.pair(leader, other)?;
        self.relations
            .entry(id)
            .or_default()
            .insert(other.to_owned(), relation);
        Ok(())
    }

    pub fn treaty_active(&self, a: &str, b: &str, now: u64) -> bool {
        self.treaties
            .get(&treaty_key(a, b))
            .is_some_and(|expiry| *expiry > now)
    }

    fn offer(&mut self, leader: PlayerId, other: &str, hours: u32) -> Result<(), &'static str> {
        let id = self.pair(leader, other)?;
        if hours == 0 {
            return Err("Treaty duration must be positive");
        }
        self.treaty_offers
            .entry(id)
            .or_default()
            .insert(other.to_owned(), hours);
        Ok(())
    }

    fn answer(
        &mut self,
        leader: PlayerId,
        from: &str,
        accept: bool,
        now: u64,
    ) -> Result<(), &'static str> {
        let id = self.pair(leader, from)?;
        let hours = self
            .treaty_offers
            .get_mut(from)
            .and_then(|offers| offers.remove(&id))
            .ok_or("No pending treaty offer")?;
        if accept {
            self.relations
                .entry(from.to_owned())
                .or_default()
                .insert(id.clone(), Relation::Neutral);
            self.relations
                .entry(id.clone())
                .or_default()
                .insert(from.to_owned(), Relation::Neutral);
            self.treaties.insert(
                treaty_key(&id, from),
                now.saturating_add(u64::from(hours) * 3_600),
            );
            if let Some(offers) = self.treaty_offers.get_mut(&id) {
                offers.remove(from);
            }
        }
        Ok(())
    }

    pub fn embargoed(&self, faction: &str, player: PlayerId) -> bool {
        self.embargoes
            .get(faction)
            .is_some_and(|players| players.contains(&player))
    }

    fn set_embargo(
        &mut self,
        leader: PlayerId,
        player: PlayerId,
        enabled: bool,
    ) -> Result<(), &'static str> {
        let id = self.leader_team(leader)?;
        let players = self.embargoes.entry(id).or_default();
        if enabled && !players.contains(&player) {
            players.push(player);
        }
        if !enabled {
            players.retain(|entry| *entry != player);
        }
        Ok(())
    }

    /// MessageAddEmbargoFaction adds each current member's UUID, even offline.
    /// This is not a standing rule against future members of the target faction.
    fn embargo_faction(&mut self, leader: PlayerId, target: &str) -> Result<(), &'static str> {
        let id = self.leader_team(leader)?;
        let team = self.teams.get(target).ok_or("Unknown faction")?;
        let players = self.embargoes.entry(id).or_default();
        let mut seen: BTreeSet<_> = players.iter().copied().collect();
        players.extend(
            team.members
                .iter()
                .map(|member| member.uuid)
                .filter(|uuid| seen.insert(*uuid)),
        );
        Ok(())
    }

    /// Recruitment combat policy follows directed diplomacy; treaties protect both sides.
    pub fn can_harm(
        &self,
        attacker: PlayerId,
        target: PlayerId,
        now: u64,
        friendly_fire: Option<bool>,
    ) -> bool {
        if attacker == target {
            return false;
        }
        self.can_harm_team(attacker, target, now, friendly_fire)
    }

    pub(crate) fn can_harm_team(
        &self,
        attacker: PlayerId,
        target: PlayerId,
        now: u64,
        friendly_fire: Option<bool>,
    ) -> bool {
        self.can_harm_factions(
            self.team_of(attacker),
            self.team_of(target),
            now,
            friendly_fire,
        )
    }

    pub(crate) fn can_harm_factions(
        &self,
        attacker: Option<&str>,
        target: Option<&str>,
        now: u64,
        friendly_fire: Option<bool>,
    ) -> bool {
        let (Some(a), Some(b)) = (attacker, target) else {
            return true;
        };
        if a == b {
            return friendly_fire
                .unwrap_or_else(|| self.teams.get(a).is_some_and(|team| team.friendly_fire));
        }
        self.relation(a, b) != Relation::Ally && !self.treaty_active(a, b, now)
    }

    pub fn player_relation(&self, attacker: PlayerId, target: PlayerId) -> Relation {
        match (self.team_of(attacker), self.team_of(target)) {
            (Some(a), Some(b)) => self.relation(a, b),
            _ => Relation::Neutral,
        }
    }

    fn declare_war(&mut self, a: &str, b: &str, now: u64) -> bool {
        if !self.teams.contains_key(a) || !self.teams.contains_key(b) {
            return false;
        }
        if a == b || self.treaty_active(a, b, now) || self.relation(a, b) == Relation::Ally {
            return false;
        }
        if self.relation(a, b) == Relation::Enemy && self.relation(b, a) == Relation::Enemy {
            return false;
        }
        let (a, b) = (a.to_owned(), b.to_owned());
        self.relations
            .entry(a.clone())
            .or_default()
            .insert(b.clone(), Relation::Enemy);
        self.relations
            .entry(b)
            .or_default()
            .insert(a, Relation::Enemy);
        true
    }
}

fn treaty_key(a: &str, b: &str) -> String {
    if a < b {
        format!("{a}|{b}")
    } else {
        format!("{b}|{a}")
    }
}

fn diplomacy_line(state: &Factions, id: &str, other: &str, now: u64) -> String {
    let remaining = state
        .treaties
        .get(&treaty_key(id, other))
        .copied()
        .unwrap_or_default()
        .saturating_sub(now);
    let offer = state
        .treaty_offers
        .get(other)
        .and_then(|offers| offers.get(id))
        .map_or_else(
            || "no incoming offer".to_owned(),
            |hours| format!("incoming offer {hours}h"),
        );
    format!(
        "{other}: {:?}; treaty {remaining}s; {offer}",
        state.relation(id, other)
    )
}

pub(crate) fn now_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_secs())
}

pub(crate) fn initialize() -> Result<(), InterfaceUnavailable> {
    let _ = DATA.set(saved_data::require()?);
    let scoreboard = moddedmc_api::scoreboard::require()?;
    scoreboard.require_friendly_invisibles()?;
    scoreboard.require_team_membership()?;
    scoreboard.require_friendly_fire()?;
    let _ = SCOREBOARD.set(scoreboard);
    player_transactions::require()?.require_archive_compare()?;
    player_damage::require()?.require_source()?;
    Ok(())
}

pub(crate) fn tick_team_options(world: World<'_>, time: u64) {
    let Some(scoreboard) = SCOREBOARD.get() else {
        return;
    };
    if !TEAM_OPTIONS_APPLIED.load(std::sync::atomic::Ordering::Acquire) {
        let rules = crate::config::faction_rules();
        let enabled = rules.global_team && rules.see_friendly_invisibles;
        if scoreboard.set_friendly_fire(None, rules.global_team && rules.friendly_fire)
            && scoreboard.set_friendly_invisibles(None, enabled)
        {
            TEAM_OPTIONS_APPLIED.store(true, std::sync::atomic::Ordering::Release);
        }
    }
    if !time.is_multiple_of(100) {
        return;
    }
    let (Ok(_guard), Some(data), Some(key)) = (EDIT.lock(), DATA.get(), KEY.get()) else {
        return;
    };
    let Ok(mut factions) = decode(data.read(&world, *key).as_deref()) else {
        return;
    };
    // UUIDs are the persistent identity; a player's current profile name is
    // the native scoreboard holder and may have changed since their last login.
    let mut changed = false;
    if let (Some(entities), Some(mobs)) = (crate::ENTITIES.get(), crate::MOBS.get()) {
        for id in entities.players(world) {
            let _ = entities.with_entity(world, id, |entity| {
                if let (Some(uuid), Some(player)) = (mobs.uuid(entity), entity.as_player())
                    && let Some(member) = factions
                        .teams
                        .values_mut()
                        .flat_map(|team| team.members.iter_mut())
                        .find(|member| member.uuid == uuid)
                    && member.name != player.name()
                {
                    member.name = player.name().to_owned();
                    changed = true;
                }
            });
        }
    }
    // Do not publish renamed membership until its authoritative save succeeds.
    if changed
        && !serde_json::to_vec(&factions)
            .is_ok_and(|bytes| data.commit(&world, *key, &bytes) == Some(true))
    {
        return;
    }
    sync_native_teams(world, &mut factions);
}

fn sync_native_teams(world: World<'_>, factions: &mut Factions) {
    let (Some(scoreboard), Some(data), Some(key)) = (SCOREBOARD.get(), DATA.get(), KEY.get())
    else {
        return;
    };
    let rules = crate::config::faction_rules();
    // Native removal only changes the in-memory board. Forgetting the
    // deletion before its checkpoint can resurrect a disbanded team after a crash.
    let removed: Vec<_> = factions
        .retired_teams
        .iter()
        .filter(|team| scoreboard.remove_team(team))
        .cloned()
        .collect();
    if !removed.is_empty() && scoreboard.flush() {
        for team in &removed {
            factions.retired_teams.remove(team);
        }
        if !serde_json::to_vec(factions)
            .is_ok_and(|bytes| data.commit(&world, *key, &bytes) == Some(true))
        {
            factions.retired_teams.extend(removed);
        }
    }
    for team in factions.teams.values() {
        let players: Vec<_> = team
            .members
            .iter()
            .map(|member| member.name.as_str())
            .collect();
        let friendly_fire = if rules.global_team {
            rules.friendly_fire
        } else {
            team.friendly_fire
        };
        let _ = scoreboard.sync_team(
            &team.id,
            &team.display_name,
            team.team_color,
            friendly_fire,
            rules.global_team && rules.see_friendly_invisibles,
            &players,
        );
    }
}

// Vanilla non-player holders are the canonical hyphenated UUID string.
fn recruit_holder(uuid: PlayerId) -> String {
    let mut holder = String::with_capacity(36);
    use std::fmt::Write as _;
    for (index, byte) in uuid.into_iter().enumerate() {
        if matches!(index, 4 | 6 | 8 | 10) {
            holder.push('-');
        }
        let _ = write!(holder, "{byte:02x}");
    }
    holder
}

pub(crate) fn claim_villager(mob: Entity<'_>, faction: &str) {
    let (Some(scoreboard), Some(mobs)) = (SCOREBOARD.get(), crate::MOBS.get()) else {
        return;
    };
    if mobs.team(mob).as_deref() != Some(faction)
        && let Some(uuid) = mobs.uuid(mob)
    {
        let _ = scoreboard.set_team_member(faction, &recruit_holder(uuid), true);
    }
}

pub(crate) fn sync_recruit_team(
    world: World<'_>,
    mob: Entity<'_>,
    recruit: &crate::model::Recruit,
) {
    let (Ok(_guard), Some(scoreboard), Some(mobs), Some(factions)) = (
        EDIT.try_lock(),
        SCOREBOARD.get(),
        crate::MOBS.get(),
        load(world),
    ) else {
        return;
    };
    if recruit.class == crate::model::Class::Noble
        && recruit.owner.is_none()
        && recruit.retained_faction.is_none()
    {
        // Claim detection manages unowned nobles like other villagers.
        return;
    }
    let desired = factions.recruit_team(recruit);
    let current = mobs.team(mob);
    if current.as_deref() == desired {
        return;
    }
    let Some(uuid) = mobs.uuid(mob) else { return };
    let holder = recruit_holder(uuid);
    if let Some(team) = desired {
        let _ = scoreboard.set_team_member(team, &holder, true);
    } else if let Some(team) = current.filter(|team| factions.teams.contains_key(team)) {
        let _ = scoreboard.set_team_member(&team, &holder, false);
    }
}

pub(crate) fn remove_recruit_holder(world: World<'_>, mob: Entity<'_>) {
    let (Some(scoreboard), Some(mobs)) = (SCOREBOARD.get(), crate::MOBS.get()) else {
        return;
    };
    if let (Some(team), Some(uuid), Some(factions)) = (mobs.team(mob), mobs.uuid(mob), load(world))
        && factions.teams.contains_key(&team)
    {
        let _ = scoreboard.set_team_member(&team, &recruit_holder(uuid), false);
    }
}

pub(crate) fn register(
    reg: &mut Registry<'_>,
    commands: Commands,
) -> Result<(), RegistrationError> {
    let data = DATA.get().ok_or(RegistrationError::InvalidDefinition)?;
    let key = data.register(reg, "factions")?;
    let _ = KEY.set(key);
    player_damage::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_pre_damage_with_source(reg, veto_player_damage)?;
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
        ("rename", Some(("value", Argument::String))),
        (
            "unit-color",
            Some(("number", Argument::Integer { min: 0, max: 15 })),
        ),
        (
            "team-color",
            Some(("number", Argument::Integer { min: 0, max: 15 })),
        ),
        ("banner", None),
        ("relation", Some(("faction", Argument::String))),
        ("treaty-offer", Some(("faction", Argument::String))),
        ("treaty-accept", Some(("faction", Argument::String))),
        ("treaty-reject", Some(("faction", Argument::String))),
        ("diplomacy", None),
        ("embargo", Some(("player", Argument::Player))),
        ("unembargo", Some(("player", Argument::Player))),
        (
            "unit-limit",
            Some(("number", Argument::Integer { min: 0, max: 1453 })),
        ),
        ("friendly-fire", Some(("value", Argument::String))),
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
            let extra = match index {
                12 => Some(("value", Argument::String)),
                13 => Some(("number", Argument::Integer { min: 1, max: 8760 })),
                _ => None,
            };
            nodes.push(Node {
                parent: Some(parent),
                name,
                argument,
                tag: extra.is_none().then_some(tag),
            });
            if let Some((name, argument)) = extra {
                nodes.push(Node {
                    parent: Some(parent + 1),
                    name,
                    argument,
                    tag: Some(tag),
                });
            }
        }
    }
    nodes.push(Node {
        parent: None,
        name: "screen",
        argument: Argument::Literal,
        tag: Some(SCREEN),
    });
    let parent = nodes.len() as u32;
    nodes.extend([
        Node {
            parent: None,
            name: "embargo-faction",
            argument: Argument::Literal,
            tag: None,
        },
        Node {
            parent: Some(parent),
            name: "faction",
            argument: Argument::String,
            tag: Some(BASE + EMBARGO_FACTION),
        },
    ]);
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

fn veto_player_damage(world: World<'_>, victim: Player<'_>, source: DamageSource<'_>) -> bool {
    let (Some(attacker), Some(mobs)) = (source.causing.or(source.direct), crate::MOBS.get()) else {
        return false;
    };
    let attacker_player = attacker.as_player().and_then(|_| mobs.uuid(attacker));
    let attacker_recruit = crate::ai::state(attacker);
    if attacker_player.is_none() && attacker_recruit.is_none() {
        return false;
    }
    let Some((victim, health, game_mode)) = victim
        .with_entity_context(|_, entity| {
            Some((
                mobs.uuid(entity)?,
                mobs.health(entity)?,
                mobs.game_mode(entity),
            ))
        })
        .flatten()
    else {
        return false;
    };
    if attacker_player == Some(victim) {
        return false;
    }
    if let Some(recruit) = &attacker_recruit
        && (recruit.owner == Some(victim)
            || recruit.target_order == Some(crate::orders::TargetOrder::Protect(victim))
            || matches!(game_mode, Some(1 | 3)))
    {
        return true;
    }
    let Some(teams) = load(world) else {
        return false;
    };
    let attacker_team = |teams: &Factions| {
        attacker_player
            .and_then(|player| teams.team_of(player))
            .or_else(|| {
                attacker_recruit
                    .as_ref()
                    .and_then(|recruit| teams.recruit_team(recruit))
            })
            .map(str::to_owned)
    };
    let attacking = attacker_team(&teams);
    let victim_team = teams.team_of(victim);
    let rules = crate::config::faction_rules();
    if !teams.can_harm_factions(
        attacking.as_deref(),
        victim_team,
        now_seconds(),
        rules.global_team.then_some(rules.friendly_fire),
    ) {
        return true;
    }
    if !matches!(game_mode, Some(1 | 3))
        && significant_hit(health, source.amount)
        && let (Some(a), Some(b)) = (attacking.as_deref(), victim_team)
        && a != b
        && (teams.relation(a, b) != Relation::Enemy || teams.relation(b, a) != Relation::Enemy)
    {
        declare_war(world, attacker_team, victim);
    }
    false
}

fn significant_hit((health, max): (f32, f32), incoming: f32) -> bool {
    incoming.is_finite() && incoming > 0.0 && health > 0.0 && health - incoming < max * 0.75
}

/// Stable faction ID for claims and other Recruits systems.
pub fn faction_of(world: World<'_>, player: PlayerId) -> Option<String> {
    load(world)?.team_of(player).map(str::to_owned)
}

pub(crate) fn messenger_leaders(
    world: World<'_>,
    sender: PlayerId,
    recipient: PlayerId,
) -> Option<(String, String)> {
    let state = load(world)?;
    let from = state.leader_team(sender).ok()?;
    let to = state.leader_team(recipient).ok()?;
    (from != to).then_some((from, to))
}

pub(crate) fn accept_messenger_treaty(
    world: World<'_>,
    sender: PlayerId,
    recipient: PlayerId,
    teams: (&str, &str),
    hours: u32,
    commit: impl FnOnce(moddedmc_api::block_output::ArchiveEdit<'_>) -> bool,
) -> bool {
    let (Ok(_guard), Some(data), Some(key)) = (EDIT.lock(), DATA.get(), KEY.get()) else {
        return false;
    };
    let expected = data.read(&world, *key);
    let Ok(mut state) = decode(expected.as_deref()) else {
        return false;
    };
    if state.leader_team(sender).ok().as_deref() != Some(teams.0)
        || state.leader_team(recipient).ok().as_deref() != Some(teams.1)
        || !(1..=8760).contains(&hours)
        || state.offer(sender, teams.1, hours).is_err()
        || state
            .answer(recipient, teams.0, true, now_seconds())
            .is_err()
    {
        return false;
    }
    let Ok(replacement) = serde_json::to_vec(&state) else {
        return false;
    };
    commit(moddedmc_api::block_output::ArchiveEdit {
        key: *key,
        expected: expected.as_deref(),
        replacement: &replacement,
    })
}

pub(crate) fn player_may_take_hit(world: World<'_>, victim: Entity<'_>, damage: f32) -> bool {
    let (Some(mobs), Some(ai), Some(entities)) = (
        crate::MOBS.get(),
        crate::MOB_AI.get(),
        crate::ENTITIES.get(),
    ) else {
        return true;
    };
    let (Some(victim_owner), Some((causing, direct))) = (mobs.uuid(victim), ai.damage_source())
    else {
        return true;
    };
    entities
        .with_entity(
            world,
            if causing >= 0 { causing } else { direct },
            |attacker| {
                let recruit = crate::ai::state(attacker);
                let source_owner = if let Some(recruit) = &recruit {
                    recruit.owner
                } else if attacker.as_player().is_some() {
                    mobs.uuid(attacker)
                } else {
                    return true;
                };
                if recruit.is_some() && source_owner == Some(victim_owner) {
                    return false;
                }
                let Some(state) = load(world) else {
                    return true;
                };
                let from = recruit
                    .as_ref()
                    .and_then(|recruit| state.recruit_team(recruit))
                    .or_else(|| source_owner.and_then(|owner| state.team_of(owner)));
                let to = state.team_of(victim_owner);
                let config = crate::config::faction_rules();
                let allowed = state.can_harm_factions(
                    from,
                    to,
                    now_seconds(),
                    config.global_team.then_some(config.friendly_fire),
                );
                if allowed
                    && let Some(owner) = source_owner
                    && mobs
                        .health(victim)
                        .is_some_and(|(health, max)| health - damage < max * 0.75)
                {
                    declare_war(
                        world,
                        |state| {
                            recruit
                                .as_ref()
                                .and_then(|recruit| state.recruit_team(recruit))
                                .or_else(|| state.team_of(owner))
                                .map(str::to_owned)
                        },
                        victim_owner,
                    );
                }
                allowed
            },
        )
        .unwrap_or(true)
}

pub(crate) fn villager_embargo(
    ctx: &mut moddedmc_api::interaction::UseMob<'_>,
) -> moddedmc_api::interaction::UseResult {
    use moddedmc_api::interaction::UseResult;
    let (Some(villager), Some(player), Some(mobs)) = (ctx.mob, ctx.player, crate::MOBS.get())
    else {
        return UseResult::Pass;
    };
    if !crate::units::is_villager_type(villager.type_id()) || mobs.kind(villager).is_some() {
        return UseResult::Pass;
    }
    if let (Some(player_id), Some(team), Some(factions)) =
        (mobs.uuid(player), mobs.team(villager), load(ctx.world))
        && factions.embargoed(&team, player_id)
    {
        let _ = mobs.message(
            player,
            "Faction embargo prevents trading with this villager",
            true,
        );
        return UseResult::Fail;
    }
    UseResult::Pass
}

pub(crate) fn declare_war(
    world: World<'_>,
    attacking_faction: impl FnOnce(&Factions) -> Option<String>,
    target: PlayerId,
) {
    let (Ok(_guard), Some(data), Some(key)) = (EDIT.lock(), DATA.get(), KEY.get()) else {
        return;
    };
    let Ok(mut state) = decode(data.read(&world, *key).as_deref()) else {
        return;
    };
    let (Some(attacker), Some(target)) = (
        attacking_faction(&state),
        state.team_of(target).map(str::to_owned),
    ) else {
        return;
    };
    if state.declare_war(&attacker, &target, now_seconds())
        && let Ok(bytes) = serde_json::to_vec(&state)
    {
        let _ = data.commit(&world, *key, &bytes);
    }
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
            .commit(&world, key, new)
            .unwrap_or(false)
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
    if tag == SCREEN {
        return i32::from(show_screen(player, "page/0"));
    }
    let arg = commands
        .string(&cmd, "faction")
        .or_else(|| commands.string(&cmd, "member"));
    let value = commands.string(&cmd, "value");
    let number = commands.integer(&cmd, "number");
    let mut target = None;
    if matches!(tag - BASE, 2 | 17 | 18)
        && !commands.select(&cmd, "player", Argument::Player, |_, entity, name| {
            target = mobs.uuid(entity).map(|uuid| Member {
                uuid,
                name: name.to_owned(),
            });
        })
    {
        return 0;
    }
    let result = execute_action(
        player,
        tag,
        ActionArgs {
            arg: arg.as_deref(),
            value: value.as_deref(),
            number,
            target,
            ..ActionArgs::default()
        },
    );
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

#[derive(Default)]
struct ActionArgs<'a> {
    arg: Option<&'a str>,
    value: Option<&'a str>,
    number: Option<i32>,
    target: Option<Member>,
    expected_faction: Option<&'a str>,
    member_id: Option<PlayerId>,
    leaving_as_leader: Option<bool>,
}

fn execute_action(
    player: &Player<'_>,
    tag: u64,
    ActionArgs {
        arg,
        value,
        number,
        target,
        expected_faction,
        member_id,
        leaving_as_leader,
    }: ActionArgs<'_>,
) -> Result<String, &'static str> {
    let mobs = crate::MOBS.get().ok_or("Faction storage unavailable")?;
    player
        .with_entity_context(|world, entity| -> Result<String, &'static str> {
            let _guard = EDIT.lock().map_err(|_| "Faction storage unavailable")?;
            let data = DATA.get().ok_or("Faction storage unavailable")?;
            let key = *KEY.get().ok_or("Faction storage unavailable")?;
            let raw = data.read(&world, key);
            let mut state = decode(raw.as_deref())?;
            let now = now_seconds();
            state.treaties.retain(|_, expiry| *expiry > now);
            let uuid = mobs.uuid(entity).ok_or("Could not resolve player UUID")?;
            state.validate_action_faction(uuid, expected_faction)?;
            let member = Member {
                uuid,
                name: player.name().to_owned(),
            };
            let rules = crate::config::faction_rules();
            let mut price = 0;
            let message = match tag - BASE {
                0 => {
                    let id = arg.ok_or("Missing faction ID")?;
                    if !crate::claim_commands::faction_id_available(world, id) {
                        return Err("Claim storage unavailable or old faction claims await cleanup");
                    }
                    match SCOREBOARD.get().and_then(|scoreboard| scoreboard.team_exists(id)) {
                        Some(false) => {}
                        Some(true) => return Err("That native scoreboard team already exists"),
                        None => return Err("Native scoreboard unavailable"),
                    }
                    state.create(id, member)?;
                    price = rules.creation_cost;
                    "Faction created"
                }
                1 => state.join(
                    arg.ok_or("Missing faction ID")?,
                    member,
                    rules.max_players,
                )?,
                2 => {
                    if !rules.manage {
                        return Err("Faction management is disabled");
                    }
                    state.invite(uuid, target.ok_or("Player unavailable")?, rules.max_players)?
                }
                22 => {
                    if !rules.manage {
                        return Err("Faction management is disabled");
                    }
                    let target = target.ok_or("Player unavailable")?;
                    let team = state.leader_team(uuid)?;
                    if !state.teams[&team].requests.iter().any(|m| m.uuid == target.uuid) {
                        return Err("Join request is no longer available");
                    }
                    state.invite(uuid, target, rules.max_players)?
                }
                3 => {
                    if let Some(expected) = leaving_as_leader
                        && state.leader_team(uuid).is_ok() != expected
                    {
                        return Err("Your leadership status has changed");
                    }
                    state.leave(uuid)?;
                    "Left faction"
                }
                4 | 5 => {
                    if !rules.manage {
                        return Err("Faction management is disabled");
                    }
                    if let Some(member) = member_id {
                        state.manage_by_id(uuid, member, tag == BASE + 5)?;
                    } else {
                        state.manage(uuid, arg.ok_or("Missing member name")?, tag == BASE + 5)?;
                    }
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
                        "{}: members [{}]; requests [{}]; leader {}; unit color {}; team color {}; configured unit limits: faction {}, member {}",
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
                            .join(", "),
                        team.members.iter().find(|member| member.uuid == team.leader).map_or("unknown", |member| member.name.as_str()),
                        team.unit_color,
                        team.team_color,
                        rules.max_npcs,
                        team.max_npcs_per_player.unwrap_or(rules.max_player_npcs),
                    ));
                }
                8..=11 | 19 | 20 => {
                    if !rules.edit { return Err("Faction editing is disabled"); }
                    let id = state.leader_team(uuid)?;
                    let team = state.teams.get_mut(&id).ok_or("Unknown faction")?;
                    match tag - BASE {
                        8 => {
                            let name = value.filter(|name| !name.trim().is_empty() && name.chars().count() <= 32).ok_or("Invalid display name")?;
                            team.display_name = name.to_owned();
                        }
                        9 => team.unit_color = number.ok_or("Missing unit color")? as u8,
                        10 => team.team_color = number.ok_or("Missing team color")? as u8,
                        11 => {
                            let banner = entity.player_selected_slot().and_then(|slot| entity.player_inventory_stack(slot)).ok_or("Hold a banner")?;
                            if !crate::model::item_id(&banner).is_some_and(|id| id.starts_with("minecraft:") && id.ends_with("_banner")) { return Err("Hold a banner"); }
                            team.banner = banner;
                        }
                        19 => team.max_npcs_per_player = Some(number.ok_or("Missing unit limit")? as u32),
                        20 => {
                            if rules.global_team { return Err("Friendly fire is controlled by server config"); }
                            team.friendly_fire = match value { Some("true") => true, Some("false") => false, _ => return Err("Use true or false") };
                        }
                        _ => unreachable!(),
                    }
                    "Faction settings updated"
                }
                12 => {
                    state.set_relation(uuid, arg.ok_or("Missing faction")?, value.and_then(Relation::parse).ok_or("Use ally, neutral or enemy")?)?;
                    "Diplomatic relation updated"
                }
                13 => {
                    state.offer(uuid, arg.ok_or("Missing faction")?, number.ok_or("Missing duration")? as u32)?;
                    "Treaty offered"
                }
                14 | 15 => {
                    state.answer(uuid, arg.ok_or("Missing faction")?, tag == BASE + 14, now)?;
                    if tag == BASE + 14 { "Treaty accepted" } else { "Treaty rejected" }
                }
                16 => {
                    let id = state.team_of(uuid).ok_or("You have no faction")?;
                    let mut lines = Vec::new();
                    for other in state.teams.keys().filter(|other| other.as_str() != id) {
                        lines.push(diplomacy_line(&state, id, other, now));
                    }
                    return Ok(if lines.is_empty() { "No other factions".to_owned() } else { lines.join("\n") });
                }
                17 | 18 => {
                    state.set_embargo(uuid, target.ok_or("Player unavailable")?.uuid, tag == BASE + 17)?;
                    "Embargo updated"
                }
                EMBARGO_FACTION => {
                    state.embargo_faction(uuid, arg.ok_or("Missing faction")?)?;
                    "Current faction members embargoed"
                }
                _ => return Err("Unknown faction command"),
            };
            let new = serde_json::to_vec(&state).map_err(|_| "Could not encode faction data")?;
            pay_and_save(world, entity, price, raw.as_deref(), &new)?;
            sync_native_teams(world, &mut state);
            Ok(message.to_owned())
        })
        .unwrap_or(Err("Player world unavailable"))
}

fn button(label: impl Into<String>, action: impl std::fmt::Display) -> MenuButton {
    MenuButton {
        label: label.into(),
        tooltip: String::new(),
        action: format!("{MENU}{action}"),
    }
}

fn menu_id(id: &str) -> String {
    // Resource-location paths are lowercase, but faction IDs are case-sensitive.
    use std::fmt::Write;
    let mut path = String::with_capacity(id.len() * 2);
    for byte in id.bytes() {
        let _ = write!(path, "{byte:02x}");
    }
    path
}

fn faction_id(path: &str) -> Option<String> {
    if path.is_empty()
        || path.len() > 64
        || !path.len().is_multiple_of(2)
        || !path.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return None;
    }
    let bytes = (0..path.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&path[i..i + 2], 16))
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    String::from_utf8(bytes).ok()
}

fn relation_menu_fields(argument: &str) -> Option<(String, String, &str)> {
    let (pair, value) = argument.rsplit_once('/')?;
    let (own, other) = pair.split_once('/')?;
    Relation::parse(value)?;
    Some((faction_id(own)?, faction_id(other)?, value))
}

fn show_screen(player: &Player<'_>, screen: &str) -> bool {
    player
        .with_entity_context(|world, sender| {
            let uuid = crate::MOBS.get()?.uuid(sender)?;
            let factions = load(world)?;
            let own = factions.team_of(uuid);
            let (view, argument) = screen.split_once('/')?;
            let (title, body, buttons) = match view {
                "page" => {
                    let page: usize = argument.parse().ok()?;
                    let mut buttons = Vec::new();
                    if let Some(id) = own {
                        buttons.push(button("My faction", format_args!("team/{}", menu_id(id))));
                    } else {
                        buttons.push(button("Create faction", "edit/new"));
                    }
                    const PAGE_SIZE: usize = 8;
                    let start = page.checked_mul(PAGE_SIZE)?;
                    for (id, team) in factions.teams.iter().skip(start).take(PAGE_SIZE) {
                        buttons.push(button(
                            &team.display_name,
                            format_args!("team/{}", menu_id(id)),
                        ));
                    }
                    if page > 0 {
                        buttons.push(button("Previous page", format_args!("page/{}", page - 1)));
                    }
                    if start.saturating_add(PAGE_SIZE) < factions.teams.len() {
                        buttons.push(button("Next page", format_args!("page/{}", page + 1)));
                    }
                    let body = if factions.teams.is_empty() {
                        "Create a faction with /recruits-faction create <name>.".to_owned()
                    } else {
                        format!("{} factions", factions.teams.len())
                    };
                    ("Recruits factions".to_owned(), body, buttons)
                }
                "team" => {
                    let id = faction_id(argument)?;
                    let id = id.as_str();
                    let team = factions.teams.get(id)?;
                    let mut buttons = vec![button("All factions", "page/0")];
                    let mut body = format!("{} members", team.members.len());
                    if own.is_none() {
                        let label = if team.invitations.contains(&uuid) {
                            "Accept invitation"
                        } else {
                            "Request to join"
                        };
                        buttons.push(button(label, format_args!("join/{argument}")));
                    }
                    if own == Some(id) {
                        let names = team
                            .members
                            .iter()
                            .take(20)
                            .map(|m| m.name.as_str())
                            .collect::<Vec<_>>()
                            .join(", ");
                        body.push_str(&format!("\n{names}"));
                        buttons.push(button(
                            "Leave faction",
                            format_args!("leave-confirm/{argument}"),
                        ));
                        if team.leader == uuid && crate::config::faction_rules().edit {
                            buttons
                                .push(button("Faction settings", format_args!("edit/{argument}")));
                        }
                        if team.leader == uuid && crate::config::faction_rules().manage {
                            buttons.push(button(
                                "Manage members",
                                format_args!("members/{argument}/0"),
                            ));
                            for member in team.requests.iter().take(8) {
                                buttons.push(button(
                                    format!("Approve {}", member.name),
                                    format_args!(
                                        "approve/{argument}/{}",
                                        crate::unit_counts::id(member.uuid)
                                    ),
                                ));
                            }
                        }
                    }
                    if let Some(own) = own.filter(|own| *own != id) {
                        let relation = factions.relation(own, id);
                        body.push_str(&format!("\nRelation: {relation:?}"));
                        if factions.treaty_active(own, id, now_seconds()) {
                            body.push_str("\nTreaty active");
                        }
                        if factions
                            .teams
                            .get(own)
                            .is_some_and(|team| team.leader == uuid)
                        {
                            for (value, label) in [
                                ("ally", "Set ally"),
                                ("neutral", "Set neutral"),
                                ("enemy", "Set enemy"),
                            ] {
                                buttons.push(button(
                                    label,
                                    format_args!("relation/{}/{argument}/{value}", menu_id(own)),
                                ));
                            }
                            buttons.push(button(
                                "Embargo current members",
                                format_args!("embargo/{}/{argument}", menu_id(own)),
                            ));
                            if factions
                                .treaty_offers
                                .get(own)
                                .is_some_and(|offers| offers.contains_key(id))
                            {
                                buttons.push(button(
                                    "Accept treaty",
                                    format_args!("accept/{argument}"),
                                ));
                                buttons.push(button(
                                    "Reject treaty",
                                    format_args!("reject/{argument}"),
                                ));
                            }
                        }
                    }
                    (team.display_name.clone(), body, buttons)
                }
                "leave-confirm" => {
                    let id = faction_id(argument)?;
                    let team = factions
                        .teams
                        .get(&id)
                        .filter(|_| own == Some(id.as_str()))?;
                    let (label, body, action) = if team.leader == uuid {
                        (
                            "Disband faction",
                            "Leaving as leader disbands the faction.",
                            "disband",
                        )
                    } else {
                        ("Leave faction", "Leave this faction?", "leave")
                    };
                    (
                        team.display_name.clone(),
                        body.into(),
                        vec![
                            button(label, format_args!("{action}/{argument}")),
                            button("Back", format_args!("team/{argument}")),
                        ],
                    )
                }
                "members" | "member" => {
                    let (path, selection) = argument.split_once('/')?;
                    let id = faction_id(path)?;
                    let team = factions.teams.get(&id).filter(|team| team.leader == uuid)?;
                    if !crate::config::faction_rules().manage {
                        return None;
                    }
                    if view == "member" {
                        let target = crate::unit_counts::parse_id(selection)?;
                        let member = team
                            .members
                            .iter()
                            .find(|member| member.uuid == target && target != uuid)?;
                        (
                            member.name.clone(),
                            "Manage faction membership".into(),
                            vec![
                                button("Remove member", format_args!("kick/{argument}")),
                                button("Transfer leadership", format_args!("promote/{argument}")),
                                button("Back", format_args!("members/{path}/0")),
                            ],
                        )
                    } else {
                        const PAGE_SIZE: usize = 8;
                        let page: usize = selection.parse().ok()?;
                        let start = page.checked_mul(PAGE_SIZE)?;
                        let mut buttons = vec![button("Back", format_args!("team/{path}"))];
                        let mut members = team
                            .members
                            .iter()
                            .filter(|member| member.uuid != uuid)
                            .skip(start);
                        for member in members.by_ref().take(PAGE_SIZE) {
                            let target = crate::unit_counts::id(member.uuid);
                            buttons
                                .push(button(&member.name, format_args!("member/{path}/{target}")));
                        }
                        if page > 0 {
                            buttons.push(button(
                                "Previous page",
                                format_args!("members/{path}/{}", page - 1),
                            ));
                        }
                        if members.next().is_some() {
                            buttons.push(button(
                                "Next page",
                                format_args!("members/{path}/{}", page + 1),
                            ));
                        }
                        ("Faction members".into(), team.display_name.clone(), buttons)
                    }
                }
                _ => return None,
            };
            player.show_menu(&Menu {
                title,
                body,
                buttons,
            });
            Some(())
        })
        .flatten()
        .is_some()
}

fn show_editor(player: &Player<'_>, path: &str, feedback: &str) {
    let _ = player.with_entity_context(|world, sender| {
        let uuid = crate::MOBS.get()?.uuid(sender)?;
        let factions = load(world)?;
        let settings = crate::config::faction_rules();
        let mut rows = vec![("All factions".into(), format!("{MENU}page/0"), false, None)];
        let title = if path == "new" && factions.team_of(uuid).is_none() {
            rows.push((
                "Create faction (ID)".into(),
                format!("{MENU}text/new/create"),
                true,
                None,
            ));
            "Create faction".to_owned()
        } else {
            let id = faction_id(path)?;
            let faction = factions.teams.get(&id).filter(|team| team.leader == uuid)?;
            if !settings.edit {
                return None;
            }
            for (label, operation, typed) in [
                ("Display name", "rename", true),
                ("Unit color (0–15)", "unit-color", true),
                ("Team color (0–15)", "team-color", true),
                ("Units per player (0–1453)", "limit", true),
                ("Friendly fire (true or false)", "friendly-fire", true),
                ("Use held banner", "banner", false),
            ] {
                if operation != "friendly-fire" || !settings.global_team {
                    rows.push((
                        label.into(),
                        format!("{MENU}text/{path}/{operation}"),
                        typed,
                        None,
                    ));
                }
            }
            faction.display_name.clone()
        };
        crate::editor::show(
            player,
            &title,
            feedback,
            &format!("{MENU}edit/{path}"),
            rows,
        );
        Some(())
    });
}

fn edit_from_menu(player: &Player<'_>, argument: &str) {
    let mut parts = argument.splitn(3, '/');
    let (Some(path), Some(op)) = (parts.next(), parts.next()) else {
        return;
    };
    let value = parts.next();
    let id = faction_id(path);
    let number = |limit: i32| {
        value?
            .parse::<i32>()
            .ok()
            .filter(|n| (0..=limit).contains(n))
    };
    let mut args = ActionArgs {
        expected_faction: id.as_deref(),
        value,
        ..ActionArgs::default()
    };
    let offset = match (path, op) {
        ("new", "create") => {
            args.arg = value;
            0
        }
        (_, "rename") if id.is_some() => 8,
        (_, "unit-color" | "team-color") if id.is_some() => {
            args.number = number(15);
            if op == "unit-color" { 9 } else { 10 }
        }
        (_, "banner") if id.is_some() => 11,
        (_, "limit") if id.is_some() => {
            args.number = number(1453);
            19
        }
        (_, "friendly-fire") if id.is_some() => 20,
        _ => return,
    };
    match execute_action(player, BASE + offset, args) {
        Ok(message) if offset == 0 => {
            player.send_message(&message);
            let _ = show_screen(player, "page/0");
        }
        Ok(message) => show_editor(player, path, &message),
        Err(error) => show_editor(player, path, error),
    }
}

pub(crate) fn menu_click(player: &Player<'_>, action: &str) {
    let Some((action, argument)) = action
        .strip_prefix(MENU)
        .and_then(|action| action.split_once('/'))
    else {
        return;
    };
    let mut embargo_source = None;
    let mut relation_source = None;
    let mut relation_value = None;
    let id = match action {
        "join" | "accept" | "reject" => faction_id(argument),
        "embargo" => {
            let Some((source, target)) = argument.split_once('/') else {
                return;
            };
            embargo_source = faction_id(source);
            faction_id(target)
        }
        "relation" => {
            let Some((source, target, value)) = relation_menu_fields(argument) else {
                return;
            };
            relation_source = Some(source);
            relation_value = Some(value);
            Some(target)
        }
        "approve" => argument
            .rsplit_once('/')
            .and_then(|(faction, _)| faction_id(faction)),
        _ => None,
    };
    let (tag, args) = match action {
        "edit" => {
            show_editor(player, argument, "");
            return;
        }
        "text" => {
            edit_from_menu(player, argument);
            return;
        }
        "page" | "team" | "leave-confirm" | "members" | "member" => {
            if !show_screen(player, &format!("{action}/{argument}")) {
                player.send_message("Faction screen is unavailable.");
            }
            return;
        }
        "leave" | "disband" | "kick" | "promote" => {
            let leaving = matches!(action, "leave" | "disband");
            let (path, member_id, tag) = if leaving {
                (argument, None, BASE + 3)
            } else {
                let Some((path, id)) = argument.split_once('/') else {
                    return;
                };
                let Some(member_id) = crate::unit_counts::parse_id(id) else {
                    return;
                };
                (
                    path,
                    Some(member_id),
                    if action == "kick" { BASE + 4 } else { BASE + 5 },
                )
            };
            let Some(id) = faction_id(path) else { return };
            match execute_action(
                player,
                tag,
                ActionArgs {
                    expected_faction: Some(&id),
                    member_id,
                    leaving_as_leader: leaving.then_some(action == "disband"),
                    ..ActionArgs::default()
                },
            ) {
                Ok(message) => {
                    player.send_message(&message);
                    let _ = show_screen(player, "page/0");
                }
                Err(error) => player.send_message(error),
            }
            return;
        }
        "join" => (
            BASE + 1,
            ActionArgs {
                arg: id.as_deref(),
                ..ActionArgs::default()
            },
        ),
        "accept" => (
            BASE + 14,
            ActionArgs {
                arg: id.as_deref(),
                ..ActionArgs::default()
            },
        ),
        "reject" => (
            BASE + 15,
            ActionArgs {
                arg: id.as_deref(),
                ..ActionArgs::default()
            },
        ),
        "relation" => (
            BASE + 12,
            ActionArgs {
                arg: id.as_deref(),
                value: relation_value,
                expected_faction: relation_source.as_deref(),
                ..ActionArgs::default()
            },
        ),
        "embargo" if embargo_source.is_some() && id.is_some() => (
            BASE + EMBARGO_FACTION,
            ActionArgs {
                arg: id.as_deref(),
                expected_faction: embargo_source.as_deref(),
                ..ActionArgs::default()
            },
        ),
        "approve" => {
            let Some(requested) = argument
                .rsplit_once('/')
                .and_then(|(_, member)| crate::unit_counts::parse_id(member))
            else {
                return;
            };
            let Some(faction_id) = id.as_deref() else {
                return;
            };
            let target = player
                .with_entity_context(|world, sender| {
                    let uuid = crate::MOBS.get()?.uuid(sender)?;
                    let factions = load(world)?;
                    let team = factions.teams.get(factions.team_of(uuid)?)?;
                    if team.leader != uuid || team.id != faction_id {
                        return None;
                    }
                    team.requests
                        .iter()
                        .find(|member| member.uuid == requested)
                        .cloned()
                })
                .flatten();
            let Some(target) = target else { return };
            // The request may have been withdrawn since the dialog opened.
            (
                BASE + 22,
                ActionArgs {
                    target: Some(target),
                    expected_faction: Some(faction_id),
                    ..ActionArgs::default()
                },
            )
        }
        _ => return,
    };
    match execute_action(player, tag, args) {
        Ok(message) => {
            player.send_message(&message);
            let _ = show_screen(player, "page/0");
        }
        Err(error) => player.send_message(error),
    }
}

pub(crate) fn handles(tag: u64) -> bool {
    (BASE..BASE + 100).contains(&tag)
}

const ADMIN_BASE: u64 = 1300;

pub(crate) fn register_admin(nodes: &mut Vec<Node<'static>>, root: u32) {
    for (manager, actions) in [
        (
            "factionManager",
            &[
                ("getLeader", 0, &["Faction"][..]),
                ("setLeader", 1, &["Faction", "Player"][..]),
                ("delete", 2, &["Faction"][..]),
                ("getNPCCount", 6, &["Faction"][..]),
                ("setNPCCount", 7, &["Faction", "Amount"][..]),
            ][..],
        ),
        (
            "diplomacyManager",
            &[
                ("setRelations", 3, &["Faction1", "Faction2", "Relation"][..]),
                ("getTreatyTime", 4, &["Faction1", "Faction2"][..]),
                ("setTreatyTime", 5, &["Faction1", "Faction2", "Minutes"][..]),
            ][..],
        ),
    ] {
        let parent = nodes.len() as u32;
        nodes.push(Node {
            parent: Some(root),
            name: manager,
            argument: Argument::Literal,
            tag: None,
        });
        for &(name, offset, args) in actions {
            let mut current = nodes.len() as u32;
            nodes.push(Node {
                parent: Some(parent),
                name,
                argument: Argument::Literal,
                tag: None,
            });
            for (index, &arg) in args.iter().enumerate() {
                let next = nodes.len() as u32;
                nodes.push(Node {
                    parent: Some(current),
                    name: arg,
                    argument: match arg {
                        "Player" => Argument::Player,
                        "Minutes" | "Amount" => Argument::Integer {
                            min: 0,
                            max: i32::MAX,
                        },
                        _ => Argument::String,
                    },
                    tag: (index + 1 == args.len()).then_some(ADMIN_BASE + offset),
                });
                current = next;
            }
        }
    }
}

pub(crate) fn handles_admin(tag: u64) -> bool {
    (ADMIN_BASE..ADMIN_BASE + 8).contains(&tag)
}

struct AdminRequest<'a> {
    offset: u64,
    faction: &'a str,
    other: Option<&'a str>,
    relation: Option<Relation>,
    minutes: Option<u32>,
    target: Option<Member>,
}

fn administer(
    state: &mut Factions,
    request: AdminRequest<'_>,
    now: u64,
) -> Result<(String, bool), &'static str> {
    let AdminRequest {
        offset,
        faction,
        other,
        relation,
        minutes,
        target,
    } = request;
    let leader = state.teams.get(faction).ok_or("Unknown faction")?.leader;
    match offset {
        0 => Ok((
            state.teams[faction]
                .members
                .iter()
                .find(|member| member.uuid == leader)
                .ok_or("Unknown faction leader")?
                .name
                .clone(),
            false,
        )),
        1 => {
            let target = target.ok_or("Select an online player")?;
            if state
                .teams
                .values()
                .any(|team| team.id != faction && team.leader == target.uuid)
            {
                return Err("Player already leads another faction");
            }
            if let Some(previous) = state
                .team_of(target.uuid)
                .filter(|id| *id != faction)
                .map(str::to_owned)
            {
                state
                    .teams
                    .get_mut(&previous)
                    .ok_or("Unknown faction")?
                    .members
                    .retain(|member| member.uuid != target.uuid);
            }
            state.clear_pending(target.uuid);
            let team = state.teams.get_mut(faction).ok_or("Unknown faction")?;
            if !team.members.iter().any(|member| member.uuid == target.uuid) {
                team.members.push(target.clone());
            }
            team.leader = target.uuid;
            Ok((format!("Faction leader is now {}", target.name), true))
        }
        2 => {
            state.leave(leader)?;
            Ok(("Faction deleted".into(), true))
        }
        3..=5 => {
            let other = other
                .filter(|id| *id != faction && state.teams.contains_key(*id))
                .ok_or("Choose a different existing faction")?;
            let key = treaty_key(faction, other);
            match offset {
                3 => {
                    let relation = relation.ok_or("Use ally, neutral or enemy")?;
                    state
                        .relations
                        .entry(faction.to_owned())
                        .or_default()
                        .insert(other.to_owned(), relation);
                    state
                        .relations
                        .entry(other.to_owned())
                        .or_default()
                        .insert(faction.to_owned(), relation);
                    Ok(("Diplomatic relations updated".into(), true))
                }
                4 => {
                    let seconds = state
                        .treaties
                        .get(&key)
                        .copied()
                        .unwrap_or_default()
                        .saturating_sub(now);
                    Ok((format!("Treaty time: {} minutes", seconds / 60), false))
                }
                _ => {
                    let minutes = minutes.ok_or("Missing treaty duration")?;
                    if minutes == 0 {
                        state.treaties.remove(&key);
                    } else {
                        state
                            .treaties
                            .insert(key, now.saturating_add(u64::from(minutes) * 60));
                    }
                    Ok(("Treaty time updated".into(), true))
                }
            }
        }
        _ => Err("Unknown admin faction command"),
    }
}

pub(crate) fn admin_command(tag: u64, cmd: Command<'_>, commands: Commands) -> i32 {
    let Some(player) = cmd.player.as_ref() else {
        cmd.reply("Faction administration requires an online operator");
        return 0;
    };
    let faction = commands
        .string(&cmd, "Faction")
        .or_else(|| commands.string(&cmd, "Faction1"));
    let other = commands.string(&cmd, "Faction2");
    let relation = commands
        .string(&cmd, "Relation")
        .and_then(|s| Relation::parse(&s.to_ascii_lowercase()));
    let minutes = commands
        .integer(&cmd, "Minutes")
        .and_then(|n| u32::try_from(n).ok());
    let mut target = None;
    if tag == ADMIN_BASE + 1
        && !commands.select(&cmd, "Player", Argument::Player, |_, entity, name| {
            target = crate::MOBS
                .get()
                .and_then(|mobs| mobs.uuid(entity))
                .map(|uuid| Member {
                    uuid,
                    name: name.to_owned(),
                });
        })
    {
        return 0;
    }
    let result = player
        .with_entity_context(|world, _| {
            let _guard = EDIT.lock().map_err(|_| "Faction storage unavailable")?;
            let data = DATA.get().ok_or("Faction storage unavailable")?;
            let key = *KEY.get().ok_or("Faction storage unavailable")?;
            let mut state = decode(data.read(&world, key).as_deref())?;
            if matches!(tag - ADMIN_BASE, 6 | 7) {
                let id = faction
                    .as_deref()
                    .filter(|id| state.teams.contains_key(*id))
                    .ok_or("Unknown faction")?;
                let amount = if tag == ADMIN_BASE + 7 {
                    Some(
                        commands
                            .integer(&cmd, "Amount")
                            .and_then(|n| u32::try_from(n).ok())
                            .ok_or("Invalid amount")?,
                    )
                } else {
                    None
                };
                let count = crate::unit_counts::faction_count(world, &state, id, amount)
                    .ok_or("Unit accounting unavailable")?;
                return Ok(format!("{id} has {count} recruits"));
            }
            let (message, changed) = administer(
                &mut state,
                AdminRequest {
                    offset: tag - ADMIN_BASE,
                    faction: faction.as_deref().ok_or("Missing faction ID")?,
                    other: other.as_deref(),
                    relation,
                    minutes,
                    target,
                },
                now_seconds(),
            )?;
            if changed {
                let bytes =
                    serde_json::to_vec(&state).map_err(|_| "Could not encode faction data")?;
                if data.commit(&world, key, &bytes) != Some(true) {
                    return Err("Could not save faction");
                }
                sync_native_teams(world, &mut state);
            }
            Ok(message)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn member(n: u8) -> Member {
        Member {
            uuid: [n; 16],
            name: format!("Player{n}"),
        }
    }

    #[test]
    fn diplomacy_line_shows_incoming_offer_without_debug_wrappers() {
        let mut state = Factions::default();
        state.create("red", member(1)).unwrap();
        state.create("blue", member(2)).unwrap();
        assert_eq!(
            diplomacy_line(&state, "red", "blue", 100),
            "blue: Neutral; treaty 0s; no incoming offer"
        );

        // The fixture has a red-to-blue offer in hours and a shared expiry
        // in seconds. The formatter must not reverse those directions or
        // change any saved data.
        state
            .treaty_offers
            .entry("red".to_owned())
            .or_default()
            .insert("blue".to_owned(), 3);
        state.treaties.insert(treaty_key("red", "blue"), 400);
        let before = serde_json::to_vec(&state).unwrap();
        assert_eq!(
            diplomacy_line(&state, "blue", "red", 100),
            "red: Neutral; treaty 300s; incoming offer 3h"
        );
        assert_eq!(
            diplomacy_line(&state, "red", "blue", 100),
            "blue: Neutral; treaty 300s; no incoming offer"
        );
        assert_eq!(
            diplomacy_line(&state, "blue", "red", 401),
            "red: Neutral; treaty 0s; incoming offer 3h"
        );
        assert_eq!(serde_json::to_vec(&state).unwrap(), before);
    }

    #[test]
    fn relation_menu_carries_both_case_sensitive_factions() {
        let source = menu_id("Red");
        let target = menu_id("blue");
        let argument = format!("{source}/{target}/ally");
        assert_eq!(
            relation_menu_fields(&argument),
            Some(("Red".into(), "blue".into(), "ally"))
        );
        for bad in [
            format!("{target}/ally"),
            format!("{source}/{target}/ally/extra"),
            format!("{source}//ally"),
            format!("not-hex/{target}/ally"),
            format!("{source}/{target}/unknown"),
        ] {
            assert!(relation_menu_fields(&bad).is_none());
        }
    }

    #[test]
    fn stale_relation_menu_does_not_follow_a_reassigned_leader() {
        let mut state = Factions::default();
        state.create("Red", member(1)).unwrap();
        state.create("blue", member(2)).unwrap();
        state.create("Green", member(3)).unwrap();
        state.add("Red", member(4), 0).unwrap();
        let argument = format!("{}/{}/ally", menu_id("Red"), menu_id("Green"));
        let (source, target, value) = relation_menu_fields(&argument).unwrap();
        state
            .validate_action_faction([1; 16], Some(&source))
            .unwrap();

        for (faction, target) in [("Red", member(4)), ("blue", member(1))] {
            administer(
                &mut state,
                AdminRequest {
                    offset: 1,
                    faction,
                    other: None,
                    relation: None,
                    minutes: None,
                    target: Some(target),
                },
                0,
            )
            .unwrap();
        }
        assert_eq!(state.leader_team([1; 16]).unwrap(), "blue");
        let before = serde_json::to_vec(&state).unwrap();
        assert_eq!(
            state.validate_action_faction([1; 16], Some(&source)),
            Err("Your faction has changed")
        );
        assert_eq!(serde_json::to_vec(&state).unwrap(), before);
        assert_eq!(state.relation("Red", &target), Relation::Neutral);
        assert_eq!(state.relation("blue", &target), Relation::Neutral);

        // The previous target-only action would have changed the new faction.
        let mut unbound = decode(Some(&before)).unwrap();
        unbound
            .set_relation([1; 16], &target, Relation::parse(value).unwrap())
            .unwrap();
        assert_eq!(unbound.relation("blue", &target), Relation::Ally);

        // A freshly opened menu and a direct command still use the live leader.
        let fresh = format!("{}/{}/ally", menu_id("blue"), menu_id("Green"));
        let (source, target, value) = relation_menu_fields(&fresh).unwrap();
        state
            .validate_action_faction([1; 16], Some(&source))
            .unwrap();
        state.validate_action_faction([1; 16], None).unwrap();
        assert!(
            state
                .set_relation([2; 16], &target, Relation::parse(value).unwrap())
                .is_err()
        );
        state
            .set_relation([1; 16], &target, Relation::parse(value).unwrap())
            .unwrap();
        assert_eq!(state.relation("blue", &target), Relation::Ally);
        assert_eq!(state.relation("Red", &target), Relation::Neutral);
    }

    #[test]
    fn embargo_snapshots_the_roster_not_the_faction_id() {
        let mut state = Factions::default();
        state.create("red", member(1)).unwrap();
        state.create("blue", member(2)).unwrap();
        state.add("blue", member(3), 0).unwrap();
        state.add("red", member(4), 0).unwrap();
        state.set_embargo([1; 16], [5; 16], true).unwrap();
        state.set_embargo([2; 16], [1; 16], true).unwrap();
        let old = serde_json::to_vec(&state).unwrap();
        assert!(state.embargo_faction([4; 16], "blue").is_err());
        assert!(state.embargo_faction([1; 16], "missing").is_err());
        assert_eq!(serde_json::to_vec(&state).unwrap(), old);

        state.embargo_faction([1; 16], "blue").unwrap();
        state.embargo_faction([1; 16], "blue").unwrap();
        state.leave([3; 16]).unwrap();
        state.add("blue", member(6), 0).unwrap();
        let mut restored = decode(Some(&serde_json::to_vec(&state).unwrap())).unwrap();
        assert_eq!(restored.embargoes["red"].len(), 3);
        assert!(restored.embargoed("red", [3; 16]));
        assert!(!restored.embargoed("red", [6; 16]));
        restored.set_embargo([1; 16], [2; 16], false).unwrap();
        assert!(!restored.embargoed("red", [2; 16]));
        assert!(restored.embargoed("red", [3; 16]));
        assert!(restored.embargoed("red", [5; 16]));
        assert!(restored.embargoed("blue", [1; 16]));
    }
}
