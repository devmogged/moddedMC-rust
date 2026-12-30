//! Server-authoritative claim commands and journaled currency purchases.
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::{Mutex, OnceLock, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    Command, InterfaceUnavailable, RegistrationError, Registry,
    abi::heightmap,
    commands::{Argument, Commands, Node},
    content::World,
    entities::{ENTITY_ALIVE, ENTITY_LIVING, ENTITY_PLAYER},
    player_transactions::{self, ArchiveEdit, ArchiveTransfers, InventorySnapshot, SlotEdit},
    saved_data::{self, Key, SavedData},
};

use crate::{
    ENTITIES, MOBS, ai,
    claims::{Chunk, Claims, safe_name},
    factions::{self, Factions, Relation},
};

static SAVED: OnceLock<SavedData> = OnceLock::new();
static TRANSFERS: OnceLock<ArchiveTransfers> = OnceLock::new();
static KEY: OnceLock<Key> = OnceLock::new();
static EDIT: Mutex<()> = Mutex::new(());

pub(crate) const FIRST_TAG: u64 = 2000;
const CREATE: u64 = FIRST_TAG;
const EXTEND: u64 = FIRST_TAG + 1;
const REMOVE: u64 = FIRST_TAG + 2;
const ABANDON: u64 = FIRST_TAG + 3;
const LIST: u64 = FIRST_TAG + 4;
const INSPECT: u64 = FIRST_TAG + 5;
const RENAME: u64 = FIRST_TAG + 6;
const FLAGS: u64 = FIRST_TAG + 7;
const ADMIN_DELETE: u64 = FIRST_TAG + 8;
const ADMIN_MARK: u64 = FIRST_TAG + 9;
const ADMIN_HEALTH: u64 = FIRST_TAG + 10;
const TRANSFER: u64 = FIRST_TAG + 11;
const POSITION_ADMIN: u64 = FIRST_TAG + 20;

pub(crate) fn register_admin(nodes: &mut Vec<Node<'static>>, root: u32) {
    let parent = nodes.len() as u32;
    nodes.push(Node {
        parent: Some(root),
        name: "claimManager",
        argument: Argument::Literal,
        tag: None,
    });
    for (offset, name, arg) in [
        (0, "getClaimAtPosition", None),
        (1, "setAdminChunk", Some("isAdmin")),
        (2, "setHealth", Some("amount")),
        (3, "getHealth", None),
        (4, "setFaction", Some("faction")),
        (5, "setOwner", Some("owner")),
        (6, "deleteClaim", None),
        (7, "setBlockBreaking", Some("enabled")),
        (8, "setBlockPlacing", Some("enabled")),
        (9, "setBlockInteraction", Some("enabled")),
        (10, "setSiege", Some("siege")),
    ] {
        let index = nodes.len() as u32;
        let tag = POSITION_ADMIN + offset;
        nodes.push(Node {
            parent: Some(parent),
            name,
            argument: Argument::Literal,
            tag: arg.is_none().then_some(tag),
        });
        if let Some(name) = arg {
            nodes.push(Node {
                parent: Some(index),
                name,
                argument: match name {
                    "amount" => Argument::Integer {
                        min: 0,
                        max: i32::MAX,
                    },
                    "owner" => Argument::Player,
                    _ => Argument::String,
                },
                tag: Some(tag),
            });
        }
    }
}

fn position_admin(
    claims: &mut Claims,
    factions: &Factions,
    chunk: Chunk,
    tag: u64,
    commands: Commands,
    command: &Command<'_>,
    recipient: Option<[u8; 16]>,
) -> Result<(String, bool), String> {
    let index = claims
        .territories
        .iter()
        .position(|claim| claim.chunks.contains(&chunk))
        .ok_or("No claim found at your position")?;
    let c = &mut claims.territories[index];
    let flag = |name| match commands.string(command, name).as_deref() {
        Some("true") => Ok(true),
        Some("false") => Ok(false),
        _ => Err("Use true or false"),
    };
    match tag - POSITION_ADMIN {
        0 => {
            return Ok((
                format!(
                    "#{} {}: {} chunks; health {}; faction {}",
                    c.id,
                    c.name,
                    c.chunks.len(),
                    c.health,
                    c.team
                ),
                false,
            ));
        }
        1 => {
            c.admin = flag("isAdmin")?;
            if c.admin && c.under_siege() {
                c.set_siege(false);
                c.health = 60 * crate::config::claims().conquer_minutes;
            }
        }
        2 => {
            c.health = commands
                .integer(command, "amount")
                .and_then(|n| u32::try_from(n).ok())
                .ok_or("Invalid health")?
        }
        3 => return Ok((format!("Claim health: {}", c.health), false)),
        4 => {
            let id = commands
                .string(command, "faction")
                .ok_or("Missing faction")?;
            let team = factions.teams.get(&id).ok_or("Unknown faction")?;
            c.team = format!("faction:{id}");
            c.owner = team.leader;
            c.set_siege(false);
        }
        5 => {
            c.owner = recipient.ok_or("Select an online player")?;
            c.team = factions
                .team_of(c.owner)
                .map_or_else(|| team_key(None, c.owner), |id| format!("faction:{id}"));
            c.set_siege(false);
        }
        6 => {
            claims.territories.remove(index);
            return Ok(("Claim deleted".into(), true));
        }
        7 => c.breaking = flag("enabled")?,
        8 => c.placement = flag("enabled")?,
        9 => c.interaction = flag("enabled")?,
        10 => {
            let enabled = flag("siege")?;
            if enabled && (c.admin || c.faction_id().is_none()) {
                return Err("Only non-admin faction claims can be besieged".into());
            }
            c.set_siege(enabled);
        }
        _ => return Err("Unknown admin claim command".into()),
    }
    Ok(("Claim updated".into(), true))
}

pub(crate) fn initialize() -> Result<(), InterfaceUnavailable> {
    let _ = SAVED.set(saved_data::require()?);
    let _ = TRANSFERS.set(player_transactions::require_archive_transfers()?);
    Ok(())
}

pub(crate) fn register(
    reg: &mut Registry<'_>,
    commands: Commands,
) -> Result<(), RegistrationError> {
    let saved = SAVED.get().ok_or(RegistrationError::InvalidDefinition)?;
    let _ = KEY.set(saved.register(reg, "claims")?);
    let mut nodes = Vec::new();
    for (name, tag, args) in [
        ("create", CREATE, &["name"][..]),
        ("extend", EXTEND, &["id"][..]),
        ("remove", REMOVE, &["id"][..]),
        ("abandon", ABANDON, &["id"][..]),
        ("list", LIST, &[][..]),
        ("inspect", INSPECT, &[][..]),
        ("rename", RENAME, &["id", "name"][..]),
        ("transfer", TRANSFER, &["id", "recipient"][..]),
        (
            "flags",
            FLAGS,
            &["id", "interaction", "placement", "breaking"][..],
        ),
    ] {
        append(&mut nodes, name, tag, args);
    }
    commands.add(reg, "recruitsclaim", "Manage territory claims", 0, &nodes)?;
    nodes.clear();
    append(&mut nodes, "delete", ADMIN_DELETE, &["id"]);
    append(&mut nodes, "mark", ADMIN_MARK, &["id", "admin"]);
    append(&mut nodes, "health", ADMIN_HEALTH, &["id", "health"]);
    commands.add(
        reg,
        "recruitsclaimadmin",
        "Administer territory claims",
        2,
        &nodes,
    )
}

fn append(nodes: &mut Vec<Node<'static>>, name: &'static str, tag: u64, args: &[&'static str]) {
    let mut parent = nodes.len() as u32;
    nodes.push(Node {
        parent: None,
        name,
        argument: Argument::Literal,
        tag: args.is_empty().then_some(tag),
    });
    for (index, &name) in args.iter().enumerate() {
        let next = nodes.len() as u32;
        nodes.push(Node {
            parent: Some(parent),
            name,
            argument: match name {
                "id" => Argument::String,
                "name" => Argument::String,
                "recipient" => Argument::Player,
                "health" => Argument::Integer {
                    min: 0,
                    max: i32::MAX,
                },
                _ => Argument::Integer { min: 0, max: 1 },
            },
            tag: (index + 1 == args.len()).then_some(tag),
        });
        parent = next;
    }
}

fn decode(before: Option<&[u8]>) -> Result<Claims, &'static str> {
    match before {
        None => Ok(Claims::default()),
        Some(bytes) => serde_json::from_slice(bytes).map_err(|_| "Claim data is unreadable"),
    }
}

fn payment_snapshot(
    mut read: impl FnMut() -> Option<InventorySnapshot>,
) -> Result<InventorySnapshot, &'static str> {
    // The host takes nonblocking inventory and save locks. Give a concurrent
    // writer one chance to finish before planning any debit. Never replay compare.
    read()
        .or_else(|| {
            std::thread::yield_now();
            read()
        })
        .ok_or("Inventory unavailable")
}

// Plan against full saved stacks; preserve all components in partial stacks.
// Never return a partial debit when the player cannot afford the purchase.
type Debit = Vec<(usize, Vec<u8>)>;
fn debit(slots: &[Vec<u8>], currency: &str, mut cost: u32) -> Option<Debit> {
    let mut edits = Vec::new();
    for (index, raw) in slots.iter().enumerate() {
        if cost == 0 {
            break;
        }
        if raw.is_empty() {
            continue;
        }
        let mut fields: HashMap<String, Value> = fastnbt::from_bytes(raw).ok()?;
        if !matches!(fields.get("id"), Some(Value::String(id)) if id == currency) {
            continue;
        }
        let Some(Value::Int(count)) = fields.get("count") else {
            return None;
        };
        let count = u32::try_from(*count).ok()?;
        let taken = count.min(cost);
        if taken == 0 {
            continue;
        }
        cost -= taken;
        let replacement = if taken == count {
            Vec::new()
        } else {
            fields.insert(
                "count".into(),
                Value::Int(i32::try_from(count - taken).ok()?),
            );
            fastnbt::to_bytes(&fields).ok()?
        };
        edits.push((index, replacement));
    }
    (cost == 0).then_some(edits)
}

pub(crate) fn command(tag: u64, command: Command<'_>) -> i32 {
    let result = run(tag, &command);
    match result {
        Ok(message) => {
            command.reply(&message);
            1
        }
        Err(message) => {
            command.reply(&message);
            0
        }
    }
}

fn run(tag: u64, command: &Command<'_>) -> Result<String, String> {
    let player = command.player.ok_or("Claims require an online player")?;
    if player.dimension() != "minecraft:overworld" {
        return Err("Claims are only available in the Overworld".into());
    }
    let commands = *crate::COMMANDS.get().ok_or("Commands unavailable")?;
    let mobs = *MOBS.get().ok_or("Mobs unavailable")?;
    let transfers = *TRANSFERS.get().ok_or("Claim transactions unavailable")?;
    let key = *KEY.get().ok_or("Claim storage unavailable")?;
    let cfg = crate::config::claims();
    let position = player.position();
    let chunk = Chunk::from_block(position.x.floor() as i32, position.z.floor() as i32);
    let mut recipient = None;
    if (tag == TRANSFER || tag == POSITION_ADMIN + 5)
        && !commands.select(
            command,
            if tag == TRANSFER {
                "recipient"
            } else {
                "owner"
            },
            Argument::Player,
            |_, entity, _| {
                recipient = mobs.uuid(entity);
            },
        )
    {
        return Err("Select an online faction member".into());
    }
    player
        .with_entity_context(|world, entity| -> Result<String, String> {
            let _guard = EDIT.lock().unwrap_or_else(PoisonError::into_inner);
            let owner = mobs.uuid(entity).ok_or("Player UUID unavailable")?;
            let creative = mobs.game_mode(entity) == Some(1);
            let factions = factions::load(world).ok_or("Faction storage unavailable")?;
            let team = player_team_key(&factions, mobs.team(entity).as_deref(), owner);
            let before = transfers
                .read(world, key)
                .ok_or("Claim storage unavailable")?;
            let mut claims = decode(before.as_deref())?;
            if (POSITION_ADMIN..POSITION_ADMIN + 11).contains(&tag) {
                let (message, changed) = position_admin(&mut claims, &factions, chunk, tag, commands, command, recipient)?;
                if changed {
                    let bytes = serde_json::to_vec(&claims).map_err(|_| "Cannot encode claims")?;
                    if !SAVED.get().is_some_and(|saved| saved.write(&world, key, &bytes)) {
                        return Err("Could not save claim".into());
                    }
                }
                return Ok(message);
            }
            if tag == LIST {
                let lines: Vec<_> = claims
                    .territories
                    .iter()
                    .map(|c| format!("#{} {} ({} chunks)", c.id, c.name, c.chunks.len()))
                    .collect();
                return Ok(if lines.is_empty() {
                    "No claims".into()
                } else {
                    lines.join("\n")
                });
            }
            if tag == INSPECT {
                let c = claims.at(chunk).ok_or("This chunk is unclaimed")?;
                return Ok(format!(
                    "#{} {}: {} chunks; health {}, interaction {}, placement {}, breaking {}, admin {}; siege {}; configured claimed-only {}, explosion protection {}, siege threshold {}, owner online required {}",
                    c.id,
                    c.name,
                    c.chunks.len(),
                    c.health,
                    c.interaction,
                    c.placement,
                    c.breaking,
                    c.admin,
                    c.main_attacker.as_deref().unwrap_or("none"),
                    cfg.require_claim,
                    cfg.protect_explosions,
                    cfg.siege_threshold,
                    cfg.siege_owner_online
                ));
            }
            if !cfg.enabled {
                return Err("Claiming is disabled".into());
            }
            let id = || -> Result<u64, String> {
                commands
                    .string(command, "id")
                    .and_then(|s| s.parse().ok())
                    .ok_or_else(|| "Invalid claim ID".into())
            };
            let mut cost = 0;
            let message = match tag {
                CREATE => {
                    if factions.team_of(owner).is_some_and(|id| factions.teams.get(id).is_none_or(|team| team.leader != owner)) {
                        return Err("Only the faction leader may create a faction claim".into());
                    }
                    let name = commands
                        .string(command, "name")
                        .ok_or("Missing claim name")?;
                    cost = claims.create(cfg, owner, &team, &name, chunk)?;
                    let c = claims.territories.last().ok_or("Claim creation failed")?;
                    format!("Created claim #{} {}", c.id, c.name)
                }
                EXTEND => {
                    let id = id()?;
                    let claim = claims.territories.iter().find(|c| c.id == id).ok_or("Unknown claim")?;
                    if !claim.can_manage(owner, &factions) { return Err("Only the claim or faction leader may manage it".into()); }
                    cost = claims.extend(cfg, id, claim.owner, chunk, chunk)?;
                    "Claim extended".into()
                }
                REMOVE => {
                    let id = id()?;
                    let claim = claims.territories.iter().find(|c| c.id == id).ok_or("Unknown claim")?;
                    if !claim.can_manage(owner, &factions) { return Err("Only the claim or faction leader may manage it".into()); }
                    claims.remove(cfg, id, claim.owner, chunk, chunk)?;
                    "Claim chunk removed".into()
                }
                TRANSFER => {
                    let id = id()?;
                    let claim = claims.territories.iter_mut().find(|c| c.id == id).ok_or("Unknown claim")?;
                    if !claim.can_manage(owner, &factions) || claim.under_siege() {
                        return Err("Only the claim or faction leader may transfer a claim outside a siege".into());
                    }
                    let target = recipient.ok_or("Missing recipient")?;
                    let faction = factions.team_of(target).ok_or("Recipient must belong to a faction")?;
                    claim.owner = target;
                    claim.team = format!("faction:{faction}");
                    "Claim transferred".into()
                }
                ABANDON | ADMIN_DELETE => {
                    let id = id()?;
                    let c = claims
                        .territories
                        .iter()
                        .find(|c| c.id == id)
                        .ok_or("Unknown claim")?;
                    if tag == ADMIN_DELETE {
                        if !creative {
                            return Err("Admin deletion requires creative mode".into());
                        }
                    } else if !c.can_manage(owner, &factions) || c.under_siege() {
                        return Err("Only the owner can abandon a non-admin claim".into());
                    }
                    claims.territories.retain(|c| c.id != id);
                    "Claim abandoned".into()
                }
                RENAME | FLAGS | ADMIN_MARK | ADMIN_HEALTH => {
                    let id = id()?;
                    let c = claims
                        .territories
                        .iter_mut()
                        .find(|c| c.id == id)
                        .ok_or("Unknown claim")?;
                    if tag == ADMIN_MARK {
                        c.admin = commands.integer(command, "admin") == Some(1);
                        if c.admin && c.under_siege() {
                            c.set_siege(false);
                            c.health = 60 * cfg.conquer_minutes;
                        }
                    } else if tag == ADMIN_HEALTH {
                        c.health = u32::try_from(commands.integer(command, "health").ok_or("Missing health")?)
                            .map_err(|_| "Invalid health")?;
                    } else {
                        if !c.can_manage(owner, &factions) {
                            return Err("Only the owner can edit a non-admin claim".into());
                        }
                        if tag == RENAME {
                            c.name = safe_name(
                                &commands.string(command, "name").ok_or("Missing name")?,
                                &c.name,
                            );
                        } else {
                            c.interaction = commands.integer(command, "interaction") == Some(1);
                            c.placement = commands.integer(command, "placement") == Some(1);
                            c.breaking = commands.integer(command, "breaking") == Some(1);
                        }
                    }
                    "Claim updated".into()
                }
                _ => return Err("Unknown claim command".into()),
            };
            let replacement = serde_json::to_vec(&claims).map_err(|_| "Cannot encode claims")?;
            if before.as_deref() == Some(replacement.as_slice()) {
                return Ok("Claim already has those settings".into());
            }
            let snapshot = payment_snapshot(|| transfers.snapshot(entity))?;
            let currency = crate::units::hire_currency();
            let cost = if creative { 0 } else { cost };
            let debit = debit(&snapshot.slots, currency, cost)
                .ok_or_else(|| format!("Need {cost} {currency} in your inventory"))?;
            let slots: Vec<_> = debit
                .iter()
                .map(|(index, raw)| SlotEdit {
                    slot: *index as u32,
                    expected: &snapshot.slots[*index],
                    replacement: raw,
                })
                .collect();
            if !transfers.compare(
                world,
                entity,
                ArchiveEdit {
                    key,
                    expected: before.as_deref(),
                    replacement: &replacement,
                    slots: &slots,
                    selected: None,
                    selected_after: None,
                    cursor: None,
                    item: None,
                },
            ) {
                return Err("Claim or inventory changed; retry the command".into());
            }
            Ok(if cost == 0 {
                message
            } else {
                format!("{message}; paid {cost} {currency}")
            })
        })
        .ok_or("Player context unavailable")?
}

pub(crate) fn team_key(team: Option<&str>, owner: [u8; 16]) -> String {
    match team.filter(|team| !team.is_empty()) {
        Some(team) => format!("team:{team}"),
        None => format!("personal:{owner:02x?}"),
    }
}

pub(crate) fn player_team_key(
    factions: &Factions,
    scoreboard: Option<&str>,
    owner: [u8; 16],
) -> String {
    factions
        .team_of(owner)
        .map_or_else(|| team_key(scoreboard, owner), |id| format!("faction:{id}"))
}

/// Prevent a newly created faction from inheriting an old faction's claims
/// before the next claim maintenance pass removes them.
pub(crate) fn faction_id_available(world: World<'_>, id: &str) -> bool {
    load_claims(world).is_some_and(|claims| {
        !claims
            .territories
            .iter()
            .any(|claim| claim.faction_id() == Some(id))
    })
}

pub(crate) fn tick(world: World<'_>, time: u64) {
    if !time.is_multiple_of(100) || world.dimension_id() != Some("minecraft:overworld") {
        return;
    }
    let (Some(saved), Some(key), Some(mobs), Some(entities)) =
        (SAVED.get(), KEY.get(), MOBS.get(), ENTITIES.get())
    else {
        return;
    };
    let _guard = EDIT.lock().unwrap_or_else(PoisonError::into_inner);
    let (Some(mut claims), Some(factions)) = (load_claims(world), factions::load(world)) else {
        return;
    };
    let before = claims.territories.len();
    claims.territories.retain(|claim| {
        claim
            .faction_id()
            .is_none_or(|id| factions.teams.contains_key(id))
    });
    let mut changed = claims.territories.len() != before;
    let mut alarms = Vec::new();
    let cfg = crate::config::claims();
    if cfg.enabled {
        let detection = time.is_multiple_of(300);
        let now = factions::now_seconds();
        for claim in &mut claims.territories {
            if claim.admin || (!detection && !claim.under_siege()) {
                continue;
            }
            let Some(defender) = claim.faction_id() else {
                continue;
            };
            let mut visited = BTreeSet::new();
            let mut counts = BTreeMap::<String, u32>::new();
            let mut defenders = 0u32;
            let mut audience = Vec::new();
            let mut villagers = Vec::new();
            let mut loaded = false;
            for chunk in &claim.chunks {
                let (Some(x), Some(z)) = (chunk.0.checked_mul(16), chunk.1.checked_mul(16)) else {
                    continue;
                };
                if world
                    .surface_height(x, z, heightmap::WORLD_SURFACE)
                    .is_none()
                {
                    continue;
                }
                loaded = true;
                for id in entities.entities_matching(
                    world,
                    [f64::from(x), -64., f64::from(z)],
                    [f64::from(x) + 16., 320., f64::from(z) + 16.],
                    -1,
                    moddedmc_api::entities::ENTITY_HANGING
                        | moddedmc_api::entities::ENTITY_PUSH_IGNORED
                        | moddedmc_api::abi::ENTITY_NON_LIVING,
                ) {
                    if visited.contains(&id) {
                        continue;
                    }
                    let side = entities
                        .with_entity(world, id, |entity| {
                            if entity.flags() & ENTITY_ALIVE == 0 {
                                return None;
                            }
                            let view = entity.view()?;
                            if view.kind & (ENTITY_LIVING | ENTITY_PLAYER) == 0 {
                                return None;
                            }
                            if Chunk::from_block(
                                view.position[0].floor() as i32,
                                view.position[2].floor() as i32,
                            ) != *chunk
                            {
                                return None;
                            }
                            visited.insert(id);
                            let player = view.kind & ENTITY_PLAYER != 0;
                            let recruit = ai::state(entity);
                            let civilian = crate::units::is_villager_type(entity.type_id())
                                && recruit.as_ref().is_none_or(|state| {
                                    state.class == crate::model::Class::Noble
                                        && state.owner.is_none()
                                });
                            if civilian {
                                villagers.push(id);
                                if detection && !claim.under_siege() {
                                    factions::claim_villager(entity, defender);
                                }
                            }
                            let team = if player {
                                factions.team_of(mobs.uuid(entity)?).map(str::to_owned)
                            } else {
                                recruit
                                    .as_ref()
                                    .and_then(|state| factions.recruit_team(state))
                                    .map(str::to_owned)
                                    .or_else(|| {
                                        mobs.team(entity)
                                            .filter(|id| factions.teams.contains_key(id))
                                    })
                            }?;
                            Some((team, player))
                        })
                        .flatten();
                    if let Some((team, player)) = side {
                        let relation = factions.relation(&team, defender);
                        let defending = team == defender || relation == Relation::Ally;
                        let attacking = relation == Relation::Enemy
                            && !factions.treaty_active(&team, defender, now);
                        if defending {
                            defenders = defenders.saturating_add(1);
                        } else if attacking {
                            let count = counts.entry(team).or_default();
                            *count = count.saturating_add(1);
                        }
                        if player && (defending || attacking) {
                            audience.push((id, attacking));
                        }
                    }
                }
            }
            if loaded {
                let active = claim.under_siege();
                let previous_owner = claim.owner;
                let attackers = counts.values().copied().fold(0u32, u32::saturating_add);
                let owner_online = !cfg.siege_owner_online
                    || active
                    || attackers < cfg.siege_threshold.max(1)
                    || entities.with_entity_uuid(world, claim.owner, |_, entity| {
                        entity.as_player().is_some()
                    }) == Some(true);
                changed |= claim.siege_step(cfg, &factions, &counts, owner_online, detection);
                let besieged = claim.under_siege();
                if besieged != active {
                    alarms.extend(villagers.into_iter().map(|id| (id, besieged)));
                }
                let result = if besieged {
                    let ratio = siege_ratio(attackers, defenders);
                    Some(format!(
                        "{} siege ? {} health, {attackers} attackers, {defenders} defenders ({ratio:.2}?)",
                        claim.name, claim.health
                    ))
                } else if previous_owner != claim.owner {
                    Some(format!("{} was conquered", claim.name))
                } else if active {
                    Some(format!("Siege ended at {}", claim.name))
                } else {
                    None
                };
                for (id, attacking) in audience {
                    let notice = result.as_deref().or_else(|| {
                        (attacking && !owner_online)
                            .then_some("Siege paused because the claim owner is offline")
                    });
                    if let Some(notice) = notice {
                        let _ = entities
                            .with_entity(world, id, |player| mobs.message(player, notice, true));
                    }
                }
            }
        }
    }
    if changed
        && let Ok(bytes) = serde_json::to_vec(&claims)
        && saved.write(&world, *key, &bytes)
    {
        for (id, alarm) in alarms {
            let _ = entities.with_entity(world, id, |villager| {
                mobs.set_villager_alarm(villager, alarm)
            });
        }
    }
}

fn siege_ratio(attackers: u32, defenders: u32) -> f64 {
    match (attackers, defenders) {
        (0, _) => 0.,
        (_, 0) => 2.,
        _ => f64::from(attackers) / f64::from(defenders),
    }
}

pub(crate) fn load_claims(world: moddedmc_api::content::World<'_>) -> Option<Claims> {
    let before = TRANSFERS.get()?.read(world, *KEY.get()?)?;
    decode(before.as_deref()).ok()
}

#[cfg(test)]
mod tests {
    use super::{InventorySnapshot, debit, payment_snapshot};
    use fastnbt::Value;
    use std::collections::HashMap;

    #[test]
    fn busy_claim_read_can_recover_a_complete_split_payment() {
        let currency = "minecraft:gold_ingot";
        let stack = fastnbt::to_bytes(&HashMap::from([
            ("id", Value::String(currency.into())),
            ("count", Value::Int(2)),
        ]))
        .unwrap();
        let mut slots = vec![Vec::new(); 41];
        slots[0] = stack.clone();
        slots[1] = stack;
        let mut reads = [
            None,
            Some(InventorySnapshot {
                slots,
                selected: 0,
                cursor: Vec::new(),
            }),
        ]
        .into_iter();
        let image = payment_snapshot(|| reads.next().unwrap()).unwrap();
        assert!(debit(&image.slots, currency, 5).is_none());
        let changes = debit(&image.slots, currency, 3).unwrap();
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[0], (0, Vec::new()));
        assert_eq!(changes[1].0, 1);
        let left: HashMap<String, Value> = fastnbt::from_bytes(&changes[1].1).unwrap();
        assert_eq!(left["id"], Value::String(currency.into()));
        assert_eq!(left["count"], Value::Int(1));
    }

    #[test]
    fn persistent_claim_read_failure_stays_closed() {
        let mut reads = 0;
        let result = payment_snapshot(|| {
            reads += 1;
            None
        });
        assert_eq!(result.err(), Some("Inventory unavailable"));
        assert_eq!(reads, 2);
    }
}
