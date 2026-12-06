//! Save-global ownership accounting; unloading a recruit does not remove it.
use std::{
    collections::BTreeMap,
    sync::{Mutex, OnceLock},
};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    commands::{Argument, Commands, Node},
    content::World,
    entities::Entity,
    saved_data::{self, Key, SavedData},
};
use serde::{Deserialize, Serialize};

use crate::{MOBS, factions::Factions, model::Recruit};

type Uuid = [u8; 16];
pub(crate) const ADMIN_GET: u64 = 1311;
pub(crate) const ADMIN_SET: u64 = 1312;
static DATA: OnceLock<SavedData> = OnceLock::new();
static KEY: OnceLock<Key> = OnceLock::new();
static OBSERVED: Mutex<BTreeMap<String, Option<Ownership>>> = Mutex::new(BTreeMap::new());

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Ownership {
    owner: Option<Uuid>,
    retained_faction: Option<String>,
}

impl Ownership {
    fn from_state(state: &Recruit) -> Option<Self> {
        (state.owner.is_some() || state.retained_faction.is_some()).then(|| Self {
            owner: state.owner,
            retained_faction: state.retained_faction.clone(),
        })
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Ledger {
    recruits: BTreeMap<String, Ownership>,
    player_adjustments: BTreeMap<String, i64>,
    faction_adjustments: BTreeMap<String, i64>,
}

pub(crate) fn id(uuid: Uuid) -> String {
    use std::fmt::Write;
    let mut result = String::with_capacity(32);
    for byte in uuid {
        let _ = write!(result, "{byte:02x}");
    }
    result
}

pub(crate) fn parse_id(text: &str) -> Option<Uuid> {
    if text.len() != 32 || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let mut uuid = [0; 16];
    for (i, byte) in uuid.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(uuid)
}

fn adjusted(raw: u32, correction: i64) -> u32 {
    (i64::from(raw) + correction).clamp(0, i64::from(i32::MAX)) as u32
}

impl Ledger {
    fn raw_player(&self, owner: Uuid) -> u32 {
        self.recruits
            .values()
            .filter(|r| r.owner == Some(owner))
            .count() as u32
    }

    fn player(&self, owner: Uuid) -> u32 {
        adjusted(
            self.raw_player(owner),
            self.player_adjustments
                .get(&id(owner))
                .copied()
                .unwrap_or(0),
        )
    }

    fn raw_faction(&self, faction: &str, factions: &Factions) -> u32 {
        self.recruits
            .values()
            .filter(|record| {
                record
                    .owner
                    .and_then(|owner| factions.team_of(owner))
                    .or(record.retained_faction.as_deref())
                    == Some(faction)
            })
            .count() as u32
    }

    fn faction(&self, faction: &str, factions: &Factions) -> u32 {
        adjusted(
            self.raw_faction(faction, factions),
            self.faction_adjustments.get(faction).copied().unwrap_or(0),
        )
    }

    fn can_hire(&self, owner: Uuid, factions: &Factions, previous: Option<&Ownership>) -> bool {
        let rules = crate::config::faction_rules();
        if previous.is_some_and(|record| record.owner == Some(owner)) {
            return true;
        }
        let Some(team) = factions
            .team_of(owner)
            .and_then(|id| factions.teams.get(id))
        else {
            return self.player(owner) < rules.max_player_npcs;
        };
        let faction_limit = if rules.max_npcs == 0 {
            u32::MAX
        } else {
            rules.max_npcs
        };
        let member_limit = if team.leader == owner {
            faction_limit
        } else {
            team.max_npcs_per_player.unwrap_or(rules.max_player_npcs)
        };
        let same_faction = previous.is_some_and(|record| {
            record
                .owner
                .and_then(|owner| factions.team_of(owner))
                .or(record.retained_faction.as_deref())
                == Some(team.id.as_str())
        });
        self.player(owner) < member_limit
            && (same_faction || self.faction(&team.id, factions) < faction_limit)
    }
}

pub(crate) fn initialize() -> Result<(), InterfaceUnavailable> {
    let _ = DATA.set(saved_data::require()?);
    Ok(())
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let data = DATA.get().ok_or(RegistrationError::InvalidDefinition)?;
    let _ = KEY.set(data.register(reg, "unit_counts")?);
    Ok(())
}

fn load(world: World<'_>) -> Option<Ledger> {
    match DATA.get()?.read(&world, *KEY.get()?) {
        Some(bytes) => serde_json::from_slice(&bytes).ok(),
        None => Some(Ledger::default()),
    }
}

fn save(world: World<'_>, ledger: &Ledger) -> bool {
    DATA.get().zip(KEY.get()).is_some_and(|(data, key)| {
        serde_json::to_vec(ledger).is_ok_and(|bytes| data.write(&world, *key, &bytes))
    })
}

fn update(world: World<'_>, mob: Entity<'_>, next: Option<Ownership>, enforce: bool) -> bool {
    let Some(key) = MOBS.get().and_then(|mobs| mobs.uuid(mob)).map(id) else {
        return false;
    };
    let Ok(mut observed) = OBSERVED.lock() else {
        return false;
    };
    if observed.get(&key) == Some(&next) {
        return true;
    }
    let Some(mut ledger) = load(world) else {
        return false;
    };
    let previous = ledger.recruits.get(&key);
    if previous == next.as_ref() {
        observed.insert(key, next);
        return true;
    }
    if enforce && let Some(owner) = next.as_ref().and_then(|record| record.owner) {
        let Some(factions) = crate::factions::load(world) else {
            return false;
        };
        if !ledger.can_hire(owner, &factions, previous) {
            return false;
        }
    }
    if let Some(record) = next.as_ref() {
        ledger.recruits.insert(key.clone(), record.clone());
    } else {
        ledger.recruits.remove(&key);
    }
    if !save(world, &ledger) {
        return false;
    }
    observed.insert(key, next);
    true
}

/// Reconcile pre-ledger saves when a recruit first becomes loaded.
pub(crate) fn observe(world: World<'_>, mob: Entity<'_>, state: &Recruit) {
    if state.owner.is_some() || state.retained_faction.is_some() {
        let _ = update(world, mob, Ownership::from_state(state), false);
    }
}

pub(crate) fn transition(world: World<'_>, mob: Entity<'_>, state: &Recruit) -> bool {
    update(world, mob, Ownership::from_state(state), true)
}

pub(crate) fn forget(world: World<'_>, mob: Entity<'_>) {
    if !update(world, mob, None, false) {
        moddedmc_api::error("recruits: failed to remove unit count");
    }
}

/// Hold the population admission guard across the journal decision.
pub(crate) fn commit_hire(
    world: World<'_>,
    mob: Uuid,
    owner: Uuid,
    commit: impl FnOnce(Option<moddedmc_api::block_output::ArchiveEdit<'_>>) -> bool,
) -> bool {
    commit_ownership(
        world,
        mob,
        Some(Ownership {
            owner: Some(owner),
            retained_faction: None,
        }),
        commit,
    )
}

pub(crate) fn commit_removal(
    world: World<'_>,
    mob: Uuid,
    commit: impl FnOnce(Option<moddedmc_api::block_output::ArchiveEdit<'_>>) -> bool,
) -> bool {
    commit_ownership(world, mob, None, commit)
}

pub(crate) fn commit_state_transition(
    world: World<'_>,
    mob: Entity<'_>,
    expected: &[u8],
    current: &Recruit,
    next: &Recruit,
) -> bool {
    let Some(mobs) = MOBS.get() else { return false };
    let Some(uuid) = mobs.uuid(mob) else {
        return false;
    };
    if mobs.state(mob).as_deref() != Some(expected) {
        return false;
    }
    // Legacy loaded recruits can acquire a ledger entry before the ownership change.
    observe(world, mob, current);
    let replacement = next.encode();
    commit_ownership(world, uuid, Ownership::from_state(next), |archive| {
        if let Some(archive) = archive {
            archive.expected.is_some_and(|before| {
                mobs.compare_state_archive(
                    mob,
                    expected,
                    &replacement,
                    archive.key,
                    before,
                    archive.replacement,
                )
            })
        } else {
            mobs.state(mob).as_deref() == Some(expected) && mobs.set_state(mob, &replacement)
        }
    })
}

fn commit_ownership(
    world: World<'_>,
    mob: Uuid,
    next: Option<Ownership>,
    commit: impl FnOnce(Option<moddedmc_api::block_output::ArchiveEdit<'_>>) -> bool,
) -> bool {
    let mob = id(mob);
    let (Some(data), Some(&key), Ok(mut observed)) = (DATA.get(), KEY.get(), OBSERVED.lock())
    else {
        return false;
    };
    let prior = data.read(&world, key);
    let mut ledger = match &prior {
        Some(bytes) => match serde_json::from_slice::<Ledger>(bytes) {
            Ok(ledger) => ledger,
            Err(_) => return false,
        },
        None => Ledger::default(),
    };
    let previous = ledger.recruits.get(&mob);
    if let Some(owner) = next.as_ref().and_then(|ownership| ownership.owner)
        && !crate::factions::load(world)
            .is_some_and(|factions| ledger.can_hire(owner, &factions, previous))
    {
        return false;
    }
    let committed = if previous == next.as_ref() {
        commit(None)
    } else {
        if let Some(next) = &next {
            ledger.recruits.insert(mob.clone(), next.clone());
        } else {
            ledger.recruits.remove(&mob);
        }
        let Ok(replacement) = serde_json::to_vec(&ledger) else {
            return false;
        };
        commit(Some(moddedmc_api::block_output::ArchiveEdit {
            key,
            expected: prior.as_deref(),
            replacement: &replacement,
        }))
    };
    if committed {
        observed.insert(mob, next);
    }
    committed
}

pub(crate) fn can_hire(world: World<'_>, owner: Uuid) -> bool {
    let Ok(_guard) = OBSERVED.lock() else {
        return false;
    };
    load(world)
        .zip(crate::factions::load(world))
        .is_some_and(|(ledger, factions)| ledger.can_hire(owner, &factions, None))
}

pub(crate) fn player_count(world: World<'_>, owner: Uuid, set: Option<u32>) -> Option<u32> {
    let _guard = OBSERVED.lock().ok()?;
    let mut ledger = load(world)?;
    if let Some(count) = set {
        ledger.player_adjustments.insert(
            id(owner),
            i64::from(count) - i64::from(ledger.raw_player(owner)),
        );
        if !save(world, &ledger) {
            return None;
        }
    }
    Some(ledger.player(owner))
}

pub(crate) fn faction_count(
    world: World<'_>,
    factions: &Factions,
    faction: &str,
    set: Option<u32>,
) -> Option<u32> {
    let _guard = OBSERVED.lock().ok()?;
    let mut ledger = load(world)?;
    if let Some(count) = set {
        ledger.faction_adjustments.insert(
            faction.to_owned(),
            i64::from(count) - i64::from(ledger.raw_faction(faction, factions)),
        );
        if !save(world, &ledger) {
            return None;
        }
    }
    Some(ledger.faction(faction, factions))
}

pub(crate) fn register_admin(nodes: &mut Vec<Node<'static>>, root: u32) {
    let parent = nodes.len() as u32;
    nodes.push(Node {
        parent: Some(root),
        name: "unitsManager",
        argument: Argument::Literal,
        tag: None,
    });
    for (name, tag) in [("getUnitsCount", ADMIN_GET), ("setUnitsCount", ADMIN_SET)] {
        let index = nodes.len() as u32;
        nodes.push(Node {
            parent: Some(parent),
            name,
            argument: Argument::Literal,
            tag: None,
        });
        nodes.push(Node {
            parent: Some(index),
            name: "Player",
            argument: Argument::Player,
            tag: (tag == ADMIN_GET).then_some(tag),
        });
        if tag == ADMIN_SET {
            nodes.push(Node {
                parent: Some(index + 1),
                name: "Amount",
                argument: Argument::Integer {
                    min: 0,
                    max: i32::MAX,
                },
                tag: Some(tag),
            });
        }
    }
}

pub(crate) fn admin_command(
    tag: u64,
    command: moddedmc_api::Command<'_>,
    commands: Commands,
) -> i32 {
    let amount = if tag == ADMIN_SET {
        let Some(n) = commands
            .integer(&command, "Amount")
            .and_then(|n| u32::try_from(n).ok())
        else {
            return 0;
        };
        Some(n)
    } else {
        None
    };
    let mut result = None;
    let selected = commands.select(
        &command,
        "Player",
        Argument::Player,
        |world, entity, name| {
            if let Some(owner) = MOBS.get().and_then(|mobs| mobs.uuid(entity)) {
                result = player_count(world, owner, amount)
                    .map(|count| format!("{name} has {count} recruits"));
            }
        },
    );
    if selected && let Some(message) = result {
        command.reply(&message);
        1
    } else {
        command.reply("Player or unit accounting unavailable");
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_count_correction_tracks_later_ownership_changes() {
        let owner = [1; 16];
        let mut ledger = Ledger::default();
        ledger.recruits.insert(
            id([2; 16]),
            Ownership {
                owner: Some(owner),
                retained_faction: None,
            },
        );
        ledger.player_adjustments.insert(id(owner), 9);
        assert_eq!(ledger.player(owner), 10);
        ledger.recruits.insert(
            id([3; 16]),
            Ownership {
                owner: Some(owner),
                retained_faction: None,
            },
        );
        assert_eq!(ledger.player(owner), 11);
        let decoded: Ledger =
            serde_json::from_slice(&serde_json::to_vec(&ledger).unwrap()).unwrap();
        assert_eq!(decoded.player(owner), 11);
    }
}
