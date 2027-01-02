//! Persistent companion missions, exposed through stock-client commands.
use std::{
    collections::BTreeMap,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use moddedmc_api::{
    Command, Menu, MenuButton, Player, Pos,
    commands::{Argument, Commands},
    content::World,
    entities::{ENTITY_ALIVE, Entity, EntityBody},
    interaction::{UseMob, UseResult},
    native_entity::PayloadEdit,
    player_transactions::{DurableMobOverflowGive, require_durable_mob_overflow_give},
};

use crate::{
    ENTITIES, MOB_AI, MOBS, ai,
    model::{Aggression, Class, Order, Recruit},
};

pub(crate) const SCOUT_START: u64 = 901;
pub(crate) const SCOUT_STOP: u64 = 902;
pub(crate) const SEND: u64 = 903;
pub(crate) const CANCEL: u64 = 904;
pub(crate) const SEND_TREATY: u64 = 908;

const SCOUT_INTERVAL_SECONDS: u8 = 60;
const ANSWER_ACTION: &str = "recruits:messenger/";
static NEXT_ANSWER: AtomicU64 = AtomicU64::new(1);
static ANSWERS: Mutex<BTreeMap<[u8; 16], Reply>> = Mutex::new(BTreeMap::new());

#[derive(Clone, Copy)]
struct Reply {
    token: u64,
    messenger: [u8; 16],
    owner: [u8; 16],
    epoch: u64,
    expires: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum MessengerPhase {
    Outbound,
    Waiting,
    Returning,
    Answering,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Delivery {
    Message(String),
    Treaty {
        hours: u32,
        from: String,
        to: String,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Mission {
    Scout {
        seconds: u8,
    },
    Messenger {
        recipient: [u8; 16],
        delivery: Delivery,
        seconds: u16,
        phase: MessengerPhase,
    },
}

impl Mission {
    pub(crate) fn encode(&self, out: &mut Vec<u8>) {
        match self {
            Self::Scout { seconds } => out.extend_from_slice(&[0, *seconds]),
            Self::Messenger {
                recipient,
                delivery,
                seconds,
                phase,
            } => {
                out.extend_from_slice(&[
                    2,
                    match phase {
                        MessengerPhase::Outbound => 0,
                        MessengerPhase::Waiting => 1,
                        MessengerPhase::Returning => 2,
                        MessengerPhase::Answering => 3,
                    },
                ]);
                out.extend_from_slice(&seconds.to_le_bytes());
                out.extend_from_slice(recipient);
                match delivery {
                    Delivery::Message(text) => {
                        out.push(0);
                        out.extend_from_slice(text.as_bytes());
                    }
                    Delivery::Treaty { hours, from, to } => {
                        out.push(1);
                        out.extend_from_slice(&hours.to_le_bytes());
                        out.push(from.len() as u8);
                        out.extend_from_slice(from.as_bytes());
                        out.extend_from_slice(to.as_bytes());
                    }
                }
            }
        }
    }

    pub(crate) fn decode(class: Class, owner: [u8; 16], bytes: &[u8]) -> Option<Self> {
        match (class, bytes) {
            (Class::Scout, [0, seconds]) if *seconds <= SCOUT_INTERVAL_SECONDS => {
                Some(Self::Scout { seconds: *seconds })
            }
            (Class::Messenger, [1, returning @ (0 | 1), lo, hi, rest @ ..]) => {
                let seconds = u16::from_le_bytes([*lo, *hi]);
                let recipient = rest.get(..16)?.try_into().ok()?;
                let text = std::str::from_utf8(rest.get(16..)?).ok()?;
                if seconds > 300 || recipient == owner || !valid_message(text) {
                    return None;
                }
                Some(Self::Messenger {
                    recipient,
                    delivery: Delivery::Message(text.to_owned()),
                    seconds,
                    phase: if *returning == 1 {
                        MessengerPhase::Returning
                    } else {
                        MessengerPhase::Outbound
                    },
                })
            }
            (Class::Messenger, [2, phase, lo, hi, rest @ ..]) => {
                let seconds = u16::from_le_bytes([*lo, *hi]);
                let recipient = rest.get(..16)?.try_into().ok()?;
                let phase = match phase {
                    0 => MessengerPhase::Outbound,
                    1 => MessengerPhase::Waiting,
                    2 => MessengerPhase::Returning,
                    3 => MessengerPhase::Answering,
                    _ => return None,
                };
                if seconds > 300 || recipient == owner {
                    return None;
                }
                let delivery = match rest.get(16..)? {
                    [0, message @ ..] => {
                        let text = std::str::from_utf8(message).ok()?;
                        if !valid_message(text) {
                            return None;
                        }
                        Delivery::Message(text.to_owned())
                    }
                    [1, a, b, c, d, len, teams @ ..] => {
                        let hours = u32::from_le_bytes([*a, *b, *c, *d]);
                        let (from, to) = teams.split_at_checked(usize::from(*len))?;
                        let from = std::str::from_utf8(from).ok()?;
                        let to = std::str::from_utf8(to).ok()?;
                        if !(1..=8760).contains(&hours)
                            || !valid_faction(from)
                            || !valid_faction(to)
                            || from == to
                        {
                            return None;
                        }
                        Delivery::Treaty {
                            hours,
                            from: from.to_owned(),
                            to: to.to_owned(),
                        }
                    }
                    _ => return None,
                };
                Some(Self::Messenger {
                    recipient,
                    delivery,
                    seconds,
                    phase,
                })
            }
            _ => None,
        }
    }
}

fn valid_message(text: &str) -> bool {
    !text.trim().is_empty() && text.len() <= 256 && !text.chars().any(char::is_control)
}

fn valid_faction(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 32
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn can_answer(mission: &Mission, player: [u8; 16]) -> bool {
    matches!(mission, Mission::Messenger {
        recipient, phase: MessengerPhase::Waiting | MessengerPhase::Answering, seconds: 1.., ..
    } if *recipient == player)
}

fn notify_player(world: World<'_>, player: [u8; 16], message: &str) {
    if let (Some(mobs), Some(entities)) = (MOBS.get(), ENTITIES.get())
        && let Some(id) = mobs.by_uuid(world, &player)
    {
        let _ = entities.with_entity(world, id, |e| mobs.message(e, message, false));
    }
}

fn return_unreachable_recipient(
    recipient: [u8; 16],
    delivery: Delivery,
    commit: impl FnOnce(Mission) -> bool,
    notify: impl FnOnce(&str),
) {
    // Preserve the delivery while returning to the owner. Announce only a
    // committed transition, as with the other messenger return notices.
    if commit(Mission::Messenger {
        recipient,
        delivery,
        seconds: 300,
        phase: MessengerPhase::Returning,
    }) {
        notify("Messenger could not reach the recipient. Returning.");
    }
}

pub(crate) fn answer(
    ctx: &UseMob<'_>,
    expected: &[u8],
    player: Entity<'_>,
    state: &Recruit,
    uuid: [u8; 16],
) -> Option<UseResult> {
    let mission = state.mission.as_ref()?;
    if !can_answer(mission, uuid) {
        return None;
    }
    let Mission::Messenger { delivery, .. } = mission else {
        return None;
    };
    if require_durable_mob_overflow_give().is_ok() {
        return Some(open_answer(ctx.mob?, player, state, uuid));
    }
    let mobs = MOBS.get()?;
    let owner = state.owner?;
    let accepted = !matches!(delivery, Delivery::Treaty { .. }) || !ctx.sneaking;
    let mut next = state.clone();
    if let Some(Mission::Messenger { phase, seconds, .. }) = next.mission.as_mut() {
        *phase = MessengerPhase::Returning;
        *seconds = 300;
    }
    let parcel = if accepted {
        next.equipment[0].take()
    } else {
        None
    };
    let committed = match delivery {
        Delivery::Treaty { hours, from, to } if accepted => {
            crate::factions::accept_messenger_treaty(
                ctx.world,
                owner,
                uuid,
                (from, to),
                *hours,
                |archive| {
                    crate::units::commit_hand(
                        ctx,
                        expected,
                        &next,
                        0,
                        parcel.as_deref(),
                        Some(archive),
                    )
                },
            )
        }
        _ => crate::units::commit_hand(ctx, expected, &next, 0, parcel.as_deref(), None),
    };
    if !committed {
        let _ = mobs.message(player, "Messenger response could not be committed", false);
        return Some(UseResult::Fail);
    }
    let reply = match delivery {
        Delivery::Message(_) => "Messenger acknowledged",
        Delivery::Treaty { .. } if accepted => "Treaty accepted",
        Delivery::Treaty { .. } => "Treaty rejected",
    };
    let _ = mobs.message(player, reply, false);
    notify_player(ctx.world, owner, reply);
    Some(UseResult::Success)
}

fn open_answer(
    messenger: Entity<'_>,
    player: Entity<'_>,
    state: &Recruit,
    recipient: [u8; 16],
) -> UseResult {
    let (Some(mobs), Some(player), Some(owner)) = (MOBS.get(), player.as_player(), state.owner)
    else {
        return UseResult::Fail;
    };
    let Some(uuid) = mobs.uuid(messenger) else {
        return UseResult::Fail;
    };
    let Some(Mission::Messenger {
        delivery,
        phase,
        seconds,
        ..
    }) = &state.mission
    else {
        return UseResult::Fail;
    };
    let body = match delivery {
        Delivery::Message(text) => text.clone(),
        Delivery::Treaty { hours, from, to } => {
            format!("{from} offers {to} a treaty for {hours} hours.")
        }
    };
    let now = moddedmc_api::tick_count();
    let token = NEXT_ANSWER.fetch_add(1, Ordering::Relaxed);
    let first_open = *phase == MessengerPhase::Waiting;
    let time = if first_open { 300 } else { *seconds };
    let Ok(mut answers) = ANSWERS.lock() else {
        return UseResult::Fail;
    };
    answers.retain(|_, reply| reply.expires > now);
    if first_open {
        let mut next = state.clone();
        if let Some(Mission::Messenger { phase, seconds, .. }) = next.mission.as_mut() {
            *phase = MessengerPhase::Answering;
            *seconds = time;
        }
        if !mobs.set_state(messenger, &next.encode()) {
            return UseResult::Fail;
        }
    }
    answers.insert(
        recipient,
        Reply {
            token,
            messenger: uuid,
            owner,
            epoch: state.ownership_epoch,
            expires: now + u64::from(time) * 20 + 20,
        },
    );
    drop(answers);
    let button = |label: &str, action| MenuButton {
        label: label.into(),
        tooltip: String::new(),
        action: format!("{ANSWER_ACTION}{token}/{action}"),
    };
    let (title, buttons) = match delivery {
        Delivery::Message(_) => ("Messenger", vec![button("Acknowledge", "accept")]),
        Delivery::Treaty { .. } => (
            "Treaty offer",
            vec![
                button("Accept treaty", "accept"),
                button("Reject treaty", "reject"),
            ],
        ),
    };
    player.show_menu(&Menu {
        title: title.into(),
        body,
        buttons,
    });
    UseResult::Success
}

pub(crate) fn answer_click(player: &Player<'_>, action: &str) {
    let Some((token, action)) = action
        .strip_prefix(ANSWER_ACTION)
        .and_then(|value| value.split_once('/'))
    else {
        return;
    };
    let (Ok(token), Some(mobs), Some(entities), Ok(give)) = (
        token.parse::<u64>(),
        MOBS.get(),
        ENTITIES.get(),
        require_durable_mob_overflow_give(),
    ) else {
        return;
    };
    let accepted = match action {
        "accept" => true,
        "reject" => false,
        _ => return,
    };
    let result = player.with_entity_context(|world, player| {
        let recipient = mobs.uuid(player)?;
        let reply = ANSWERS.lock().ok()?.get(&recipient).copied()?;
        if reply.token != token || reply.expires <= moddedmc_api::tick_count() {
            return None;
        }
        entities.with_entity(world, mobs.by_uuid(world, &reply.messenger)?, |messenger| {
            let expected = mobs.state(messenger)?;
            let state = Recruit::decode(&expected)?;
            if state.owner != Some(reply.owner)
                || state.ownership_epoch != reply.epoch
                || messenger.flags() & ENTITY_ALIVE == 0
                || ai::distance_squared(player.view()?.position, messenger.view()?.position) > 64.
            {
                return None;
            }
            let mission = state.mission.as_ref()?;
            if !matches!(
                mission,
                Mission::Messenger {
                    phase: MessengerPhase::Answering,
                    ..
                }
            ) || !can_answer(mission, recipient)
            {
                return None;
            }
            let Mission::Messenger { delivery, .. } = mission else {
                return None;
            };
            let response = complete_answer(
                world, player, messenger, reply, recipient, &expected, &state, delivery, accepted,
                give,
            )?;
            if let Ok(mut answers) = ANSWERS.lock() {
                answers.remove(&recipient);
            }
            notify_player(world, reply.owner, response);
            Some(response)
        })?
    });
    player.send_message(
        result
            .flatten()
            .unwrap_or("Messenger reply could not be committed. Right-click nearby to reopen."),
    );
}

#[allow(clippy::too_many_arguments)]
fn complete_answer(
    world: World<'_>,
    player: Entity<'_>,
    messenger: Entity<'_>,
    reply: Reply,
    recipient: [u8; 16],
    expected: &[u8],
    state: &Recruit,
    delivery: &Delivery,
    accepted: bool,
    give: DurableMobOverflowGive,
) -> Option<&'static str> {
    let mut next = state.clone();
    if let Some(Mission::Messenger { phase, seconds, .. }) = next.mission.as_mut() {
        *phase = MessengerPhase::Returning;
        *seconds = 300;
    }
    let parcel = if accepted {
        next.equipment[0].take()
    } else {
        None
    };
    let replacement = next.encode();
    let commit = |archive: Option<moddedmc_api::block_output::ArchiveEdit<'_>>| {
        give.give(
            world,
            player,
            messenger,
            reply.messenger,
            parcel.as_deref(),
            PayloadEdit {
                expected,
                replacement: &replacement,
            },
            archive,
        )
    };
    let (committed, label) = match delivery {
        Delivery::Message(_) if accepted => (commit(None), "Messenger acknowledged"),
        Delivery::Message(_) => return None,
        Delivery::Treaty { hours, from, to } if accepted => (
            crate::factions::accept_messenger_treaty(
                world,
                reply.owner,
                recipient,
                (from, to),
                *hours,
                |archive| commit(Some(archive)),
            ),
            "Treaty accepted",
        ),
        Delivery::Treaty { .. } => (commit(None), "Treaty rejected"),
    };
    committed.then_some(label)
}

pub(crate) fn load_parcel(
    ctx: &UseMob<'_>,
    mob: Entity<'_>,
    player: Entity<'_>,
    mut state: Recruit,
) -> UseResult {
    let (Some(mobs), Some(bytes)) = (MOBS.get(), ctx.stack.read()) else {
        return UseResult::Fail;
    };
    if bytes.len() > crate::model::MAX_EQUIPMENT_ITEM_BYTES
        || crate::model::item_id(&bytes).is_none()
    {
        return UseResult::Fail;
    }
    let Some(expected) = mobs.state(mob) else {
        return UseResult::Fail;
    };
    let previous = state.equipment[0]
        .replace(bytes.clone())
        .unwrap_or_default();
    if previous == bytes || !ctx.compare_hand_entity(&bytes, &previous, &expected, &state.encode())
    {
        return UseResult::Fail;
    }
    let _ = mobs.message(player, "Messenger parcel loaded", false);
    UseResult::Success
}

pub(crate) fn delivering(state: &Recruit) -> bool {
    matches!(state.mission, Some(Mission::Messenger { .. }))
}

// Use only loaded columns. Reject rooftops and other distant vertical surfaces.
fn landing_near(world: World<'_>, target: [f64; 3]) -> Option<[f64; 3]> {
    for (dx, dz) in [(4, 0), (-4, 0), (0, 4), (0, -4), (3, 3), (-3, -3)] {
        let x = target[0].floor() as i32 + dx;
        let z = target[2].floor() as i32 + dz;
        if let Some(y) = world.safe_landing_y_loaded(x, z)
            && (f64::from(y) - target[1]).abs() <= 4.0
        {
            return Some([f64::from(x) + 0.5, f64::from(y), f64::from(z) + 0.5]);
        }
    }
    None
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter()
        .zip(b)
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f64>()
        .sqrt()
}

// MessageScoutTask searches the sender's bounding box inflated by 16 blocks.
fn scout_in_range(sender: EntityBody, scout: EntityBody) -> bool {
    (0..3).all(|axis| {
        scout.max[axis] > sender.min[axis] - 16.0 && scout.min[axis] < sender.max[axis] + 16.0
    })
}

pub(crate) fn command(tag: u64, command: Command<'_>, commands: Commands) -> i32 {
    let (Some(player), Some(mobs), Some(entities)) = (command.player, MOBS.get(), ENTITIES.get())
    else {
        return 0;
    };
    let mut recruit = None;
    if !commands.select(&command, "recruit", Argument::Entity, |_, e, _| {
        recruit = mobs.uuid(e);
    }) {
        return 0;
    }
    let Some(recruit) = recruit else {
        return 0;
    };
    let mut recipient = None;
    if matches!(tag, SEND | SEND_TREATY)
        && !commands.select(&command, "recipient", Argument::Player, |_, e, _| {
            recipient = mobs.uuid(e);
        })
    {
        return 0;
    }
    let text = if tag == SEND {
        commands
            .string(&command, "message")
            .filter(|s| valid_message(s))
    } else {
        None
    };
    let hours = commands
        .integer(&command, "hours")
        .filter(|hours| (1..=8760).contains(hours));
    let changed = player
        .with_entity_context(|world, sender| {
            let owner = mobs.uuid(sender)?;
            let id = mobs.by_uuid(world, &recruit)?;
            let center = sender.view()?.position;
            entities.with_entity(world, id, |mob| {
                let Some(mut state) = ai::state(mob) else {
                    return false;
                };
                let was_listening = state.listens_to_owner();
                if state.owner != Some(owner) || mob.flags() & ENTITY_ALIVE == 0 {
                    return false;
                }
                if matches!(tag, SCOUT_START | SCOUT_STOP) {
                    if !sender
                        .body()
                        .zip(mob.body())
                        .is_some_and(|(sender, scout)| scout_in_range(sender, scout))
                    {
                        return false;
                    }
                } else if mob
                    .view()
                    .is_none_or(|v| distance(center, v.position) > 64.0)
                {
                    return false;
                }
                match (tag, state.class) {
                    (SCOUT_START, Class::Scout) => {
                        state.mission = Some(Mission::Scout {
                            seconds: SCOUT_INTERVAL_SECONDS,
                        })
                    }
                    (SCOUT_STOP, Class::Scout) => state.mission = None,
                    (SEND | SEND_TREATY, Class::Messenger) if state.mission.is_none() => {
                        let Some(recipient) = recipient else {
                            return false;
                        };
                        if recipient == owner || mobs.by_uuid(world, &recipient).is_none() {
                            return false;
                        }
                        let delivery = if tag == SEND {
                            let Some(text) = text.as_ref() else {
                                return false;
                            };
                            Delivery::Message(text.clone())
                        } else {
                            let Some((from, to)) =
                                crate::factions::messenger_leaders(world, owner, recipient)
                            else {
                                return false;
                            };
                            let Some(hours) = hours else {
                                return false;
                            };
                            Delivery::Treaty {
                                hours: hours as u32,
                                from,
                                to,
                            }
                        };
                        state.anchor = mob.view().map_or(center, |v| v.position);
                        state.order = Order::Hold;
                        state.clear_formation();
                        state.target_order = None;
                        state.aggression = Aggression::Passive;
                        state.move_target = None;
                        state.mission = Some(Mission::Messenger {
                            recipient,
                            delivery,
                            seconds: 300,
                            phase: MessengerPhase::Outbound,
                        });
                    }
                    (CANCEL, Class::Messenger) => {
                        let Some(Mission::Messenger { phase, seconds, .. }) =
                            state.mission.as_mut()
                        else {
                            return false;
                        };
                        *phase = MessengerPhase::Returning;
                        *seconds = 300;
                    }
                    _ => return false,
                }
                if !mobs.set_state(mob, &state.encode()) {
                    return false;
                }
                // ScoutEntity.startTask scans immediately and resets the minute timer.
                // Only notify after the host accepts the new mission.
                if tag == SCOUT_START {
                    report(world, mob, &state, owner);
                }
                if state.listens_to_owner() != was_listening {
                    crate::maintenance::enqueue_groups(world, mob, &state);
                }
                true
            })
        })
        .flatten()
        .unwrap_or(false);
    command.reply(if changed { "Companion mission updated" } else { "Select your own nearby companion and a valid mission (message: 1–256 bytes, same dimension)" });
    i32::from(changed)
}

/// ScoutEntity.findNonFriendlyEntities uses blockPosition(), then truncates
/// sqrt(distSqr). Fractional offsets must not change the bearing or range.
fn scout_observation(from: Pos, to: Pos) -> (i32, &'static str) {
    let angle = f64::from(to.z - from.z)
        .atan2(f64::from(to.x - from.x))
        .to_degrees();
    let index = ((angle.rem_euclid(360.) + 22.5) / 45.) as usize % 8;
    let direction = [
        "east",
        "southeast",
        "south",
        "southwest",
        "west",
        "northwest",
        "north",
        "northeast",
    ][index];
    (distance(from.center(), to.center()) as i32, direction)
}

// FormationUtils.getCenterOfPositions averages *positions*, then casts the
// mean to int. At negative coordinates this differs from blockPosition().
fn scout_group_block(total: [f64; 3], count: u32) -> Pos {
    let [x, y, z] = total.map(|value| (value / f64::from(count)) as i32);
    Pos { x, y, z }
}

fn report(world: World<'_>, mob: Entity<'_>, state: &Recruit, owner: [u8; 16]) {
    let (Some(mobs), Some(entities), Some(ai), Some(view)) =
        (MOBS.get(), ENTITIES.get(), crate::MOB_AI.get(), mob.view())
    else {
        return;
    };
    let Some(owner_id) = mobs.by_uuid(world, &owner) else {
        return;
    };
    if state.aggression == Aggression::Passive {
        return;
    }
    let factions = std::cell::OnceCell::new();
    let center = Pos::from_coords(view.position);
    let (min, max) = mob
        .body()
        .map_or((view.position, view.position), |body| (body.min, body.max));
    let mut players = BTreeMap::new();
    let mut troops = BTreeMap::new();
    for id in entities.entities_matching(
        world,
        min.map(|v| v - 200.),
        max.map(|v| v + 200.),
        mob.id(),
        moddedmc_api::entities::ENTITY_HANGING
            | moddedmc_api::entities::ENTITY_PUSH_IGNORED
            | moddedmc_api::abi::ENTITY_NON_LIVING,
    ) {
        if !ai::target_allowed(state, world, mob, id, false, &factions) {
            continue;
        }
        let _ = entities.with_entity(world, id, |e| {
            if e.flags() & ENTITY_ALIVE == 0 || mobs.uuid(e) == Some(owner) {
                return;
            }
            let is_player = matches!(e.type_id(), "player" | "minecraft:player");
            let other = if is_player { None } else { ai::state(e) };
            if !is_player && other.is_none() {
                return;
            }
            let team = if is_player {
                mobs.uuid(e)
                    .and_then(|uuid| factions.get()?.as_ref()?.team_of(uuid).map(str::to_owned))
            } else {
                // ScoutEntity groups remaining visible recruits by the troop's
                // own team, even after that troop was released from its owner.
                mobs.team(e)
            };
            if other.as_ref().is_some_and(|r| {
                r.owner == Some(owner) || (state.group.is_some() && state.group == r.group)
            }) {
                return;
            }
            if is_player && mobs.game_mode(e) == Some(3) {
                return;
            }
            let Some(v) = e.view() else {
                return;
            };
            let p = v.position;
            if !ai.can_see(mob, e) {
                return;
            }
            if is_player {
                if let Some(uuid) = mobs.uuid(e) {
                    players.insert(
                        uuid,
                        (e.display_name().unwrap_or_else(|| "Player".into()), team, p),
                    );
                }
            } else if let Some(other) = other {
                let entry = troops
                    .entry((other.owner, team))
                    .or_insert((0u32, [0.0; 3]));
                entry.0 += 1;
                for (total, coordinate) in entry.1.iter_mut().zip(p) {
                    *total += coordinate;
                }
            }
        });
    }
    let _ = entities.with_entity(world, owner_id, |recipient| {
        for (uuid, (name, team, p)) in &players {
            let count: u32 = troops
                .iter()
                .filter(|((owner, _), _)| *owner == Some(*uuid))
                .map(|(_, (n, _))| *n)
                .sum();
            let label = team.as_ref().map_or_else(
                || name.clone(),
                |team| {
                    let display = factions
                        .get()
                        .and_then(Option::as_ref)
                        .and_then(|f| f.teams.get(team))
                        .map_or(team.as_str(), |f| f.display_name.as_str());
                    format!("{name} ({display})")
                },
            );
            let (blocks, direction) = scout_observation(center, Pos::from_coords(*p));
            let _ = mobs.message(
                recipient,
                &format!("Scout: {label}, {count} recruits, {blocks} blocks {direction}"),
                false,
            );
        }
        let mut groups = BTreeMap::new();
        for ((owner, team), (n, p)) in troops {
            if owner.is_some_and(|uuid| players.contains_key(&uuid)) {
                continue;
            }
            let entry = groups.entry(team).or_insert((0u32, [0.0; 3]));
            entry.0 += n;
            for (total, coordinate) in entry.1.iter_mut().zip(p) {
                *total += coordinate;
            }
        }
        let air = (!groups.is_empty())
            .then(crate::units::formation_air_states)
            .flatten();
        for (team, (n, total)) in groups {
            let mut point = scout_group_block(total, n);
            // A centroid can lie in an unloaded chunk between two visible
            // groups. Keep its mean Y rather than loading terrain for a report.
            if let Some(air) = air
                && crate::units::formation_column_is_air(world, air, point) == Some(false)
                && let Some(y) = world.surface_height(
                    point.x,
                    point.z,
                    moddedmc_api::abi::heightmap::WORLD_SURFACE,
                )
            {
                point.y = y;
            }
            let (blocks, direction) = scout_observation(center, point);
            let _ = mobs.message(
                recipient,
                &format!(
                    "Scout: {n} recruits ({}) {blocks} blocks {direction}",
                    team.as_deref().unwrap_or("No Team"),
                ),
                false,
            );
        }
    });
}

// MessengerEntity.tick uses different arrival boundaries for the two
// legs. Compare distanceToSqr directly: sqrt(60)^2 can round above 60.
fn messenger_arrived(squared: f64, returning: bool) -> bool {
    if returning {
        squared < 50.
    } else {
        squared <= 60.
    }
}

// MessengerEntity.WAITING faces the opened delivery's recipient once a second.
// The native phase is Answering; the unopened Waiting phase must remain unchanged.
fn answering_eyes(
    phase: MessengerPhase,
    seconds: u16,
    recipient: [u8; 16],
    observe: impl FnOnce() -> Option<([u8; 16], [f64; 3], f64)>,
) -> Option<[f64; 3]> {
    if phase != MessengerPhase::Answering || seconds <= 1 {
        return None;
    }
    let (uuid, mut position, height) = observe()?;
    if uuid != recipient || !height.is_finite() || height < 0.0 {
        return None;
    }
    position[1] += height;
    position
        .iter()
        .all(|value| value.is_finite())
        .then_some(position)
}

pub(crate) fn tick(world: World<'_>, mob: Entity<'_>, mut state: Recruit) {
    let (Some(mobs), Some(entities), Some(ai), Some(owner), Some(view)) = (
        MOBS.get(),
        ENTITIES.get(),
        MOB_AI.get(),
        state.owner,
        mob.view(),
    ) else {
        return;
    };
    match state.mission.take() {
        Some(Mission::Scout { seconds }) => {
            state.mission = Some(Mission::Scout {
                seconds: if seconds <= 1 {
                    SCOUT_INTERVAL_SECONDS
                } else {
                    seconds - 1
                },
            });
            if mobs.set_state(mob, &state.encode()) && seconds <= 1 {
                report(world, mob, &state, owner);
            }
        }
        Some(Mission::Messenger {
            recipient,
            delivery,
            seconds,
            phase,
        }) => {
            let returning = phase == MessengerPhase::Returning;
            let target = if returning { owner } else { recipient };
            let target_id = mobs.by_uuid(world, &target);
            let position = target_id.and_then(|id| {
                entities
                    .with_entity(world, id, |e| {
                        (e.flags() & ENTITY_ALIVE != 0)
                            .then(|| e.view().map(|v| v.position))
                            .flatten()
                    })
                    .flatten()
            });
            if matches!(phase, MessengerPhase::Waiting | MessengerPhase::Answering) {
                ai.stop(mob);
                state.mission = Some(Mission::Messenger {
                    recipient,
                    delivery,
                    seconds: if seconds <= 1 { 300 } else { seconds - 1 },
                    phase: if seconds <= 1 {
                        MessengerPhase::Returning
                    } else {
                        phase
                    },
                });
                if !mobs.set_state(mob, &state.encode()) {
                    return;
                }
                if seconds <= 1 {
                    // Arrived without opening and opened without a reply are distinct
                    // outcomes in MessengerEntity. Neither consumes the held parcel.
                    let notice = if phase == MessengerPhase::Answering {
                        "Messenger is returning: the recipient opened the delivery but did not reply."
                    } else {
                        "Messenger is returning: the recipient did not open the delivery."
                    };
                    notify_player(world, owner, notice);
                } else if let Some(eyes) = answering_eyes(phase, seconds, recipient, || {
                    entities
                        .with_entity(world, target_id?, |player| {
                            if player.flags() & ENTITY_ALIVE == 0 || player.as_player().is_none() {
                                return None;
                            }
                            Some((
                                mobs.uuid(player)?,
                                player.view()?.position,
                                player.eye_height()?,
                            ))
                        })
                        .flatten()
                }) {
                    ai.look_at(mob, eyes);
                }
                return;
            }
            let destination = if returning {
                position.unwrap_or(state.anchor)
            } else if let Some(p) = position {
                p
            } else {
                return_unreachable_recipient(
                    recipient,
                    delivery,
                    |mission| {
                        state.mission = Some(mission);
                        mobs.set_state(mob, &state.encode())
                    },
                    |notice| notify_player(world, owner, notice),
                );
                return;
            };
            let arrived =
                messenger_arrived(ai::distance_squared(view.position, destination), returning);
            if returning && ((arrived && seconds <= 295) || seconds == 0) {
                state.order = if position.is_some() {
                    Order::Follow
                } else {
                    Order::Hold
                };
                state.anchor = view.position;
                state.move_target = None;
                // The active mission suppresses Listen. Only arrival at the
                // owner restores it, not a timeout or an offline fallback.
                if arrived && position.is_some() {
                    state.listening = true;
                }
                if mobs.set_state(mob, &state.encode()) {
                    ai.stop(mob);
                    if state.listens_to_owner() {
                        crate::maintenance::enqueue_groups(world, mob, &state);
                    }
                }
                return;
            }
            if !returning && ((arrived && seconds <= 290) || seconds == 0) {
                let waiting = arrived;
                state.mission = Some(Mission::Messenger {
                    recipient,
                    delivery: delivery.clone(),
                    seconds: if waiting { 75 } else { 300 },
                    phase: if waiting {
                        MessengerPhase::Waiting
                    } else {
                        MessengerPhase::Returning
                    },
                });
                if mobs.set_state(mob, &state.encode())
                    && waiting
                    && let Some(id) = target_id
                {
                    ai.stop(mob);
                    // MessengerEntity.arriveAtTargetPlayer announces arrival
                    // with the second vanilla goat-horn variant, once.
                    if let Some(effects) = crate::EFFECTS.get() {
                        let seed = moddedmc_api::tick_count() ^ mob.id() as u64;
                        let pitch = 0.8 + (seed % 401) as f32 / 1000.0;
                        let _ = effects.play_sound(
                            world,
                            view.position,
                            "minecraft:item.goat_horn.sound.1",
                            moddedmc_api::effects::SOUND_NEUTRAL,
                            20.0,
                            pitch,
                        );
                    }
                    let sender = mobs
                        .by_uuid(world, &owner)
                        .and_then(|id| {
                            entities
                                .with_entity(world, id, |e| e.display_name())
                                .flatten()
                        })
                        .unwrap_or_else(|| "Recruit owner".into());
                    let message = match delivery {
                        Delivery::Message(text) => format!(
                            "Messenger from {sender}: {text}. Right-click the messenger to respond and collect any parcel."
                        ),
                        Delivery::Treaty { hours, from, .. } => format!(
                            "Treaty from {sender} ({from}) for {hours} hours. Right-click the messenger to respond."
                        ),
                    };
                    let _ = entities.with_entity(world, id, |e| mobs.message(e, &message, false));
                    notify_player(world, owner, "Messenger reached its recipient");
                }
                return;
            }
            // The source teleports close to the recipient, then approaches on foot.
            // Fall back to loaded navigation when there is no safe landing.
            let seconds = seconds.saturating_sub(1);
            if (returning && seconds == 295 || !returning && seconds == 290)
                && !arrived
                && let Some(landing) = landing_near(world, destination)
            {
                let mounted = mob.vehicle().and_then(|id| {
                    entities.with_entity(world, id, |vehicle| {
                        let kind = vehicle.type_id();
                        if !matches!(
                            kind.strip_prefix("minecraft:").unwrap_or(kind),
                            "horse" | "donkey" | "mule" | "skeleton_horse" | "zombie_horse"
                        ) {
                            return false;
                        }
                        vehicle.teleport_with_passengers(landing, 0, |_| {});
                        true
                    })
                });
                if mounted != Some(true) {
                    mob.set_position(landing);
                }
            }
            if (returning && seconds <= 295) || (!returning && seconds <= 290) {
                let _ = ai.walk_to(mob, destination, 1.1);
            }
            state.mission = Some(Mission::Messenger {
                recipient,
                delivery,
                seconds,
                phase,
            });
            let _ = mobs.set_state(mob, &state.encode());
        }
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::{Delivery, MessengerPhase, Mission, return_unreachable_recipient};

    #[test]
    fn scout_tasks_require_overlap_with_the_senders_inflated_box() {
        use super::{EntityBody, scout_in_range};

        let sender = EntityBody {
            min: [-0.25, 10.0, -0.25],
            max: [0.25, 12.0, 0.25],
            ..Default::default()
        };
        let mut scout = EntityBody {
            min: [16.0, 27.75, -16.5],
            max: [16.5, 29.75, -16.0],
            ..Default::default()
        };
        assert!(scout_in_range(sender, scout));
        scout.min[0] = 16.25;
        assert!(!scout_in_range(sender, scout));
        scout.min[0] = 16.0;
        scout.max[2] = -16.25;
        assert!(!scout_in_range(sender, scout));
        scout.max[2] = -16.0;
        scout.min[1] = 28.0;
        assert!(!scout_in_range(sender, scout));
    }

    #[test]
    fn unreachable_recipient_keeps_delivery_and_notifies_only_after_commit() {
        let recipient = [7; 16];
        for delivery in [
            Delivery::Message("parcel note".to_owned()),
            Delivery::Treaty {
                hours: 2,
                from: "blue".to_owned(),
                to: "red".to_owned(),
            },
        ] {
            for success in [false, true] {
                let commit_called = Cell::new(false);
                let notified = Cell::new(false);
                return_unreachable_recipient(
                    recipient,
                    delivery.clone(),
                    |mission| {
                        assert_eq!(
                            mission,
                            Mission::Messenger {
                                recipient,
                                delivery: delivery.clone(),
                                seconds: 300,
                                phase: MessengerPhase::Returning,
                            }
                        );
                        assert!(!notified.get());
                        commit_called.set(true);
                        success
                    },
                    |notice| {
                        assert!(commit_called.get());
                        assert!(success);
                        assert_eq!(
                            notice,
                            "Messenger could not reach the recipient. Returning."
                        );
                        notified.set(true);
                    },
                );
                assert!(commit_called.get());
                assert_eq!(notified.get(), success);
            }
        }
    }
}

#[cfg(test)]
mod mission_tests {
    use super::*;

    #[test]
    fn courier_uses_different_arrival_boundaries_and_stays_unavailable_until_idle() {
        assert!(messenger_arrived(60., false));
        assert!(!messenger_arrived(60.001, false));
        assert!(messenger_arrived(49.999, true));
        assert!(!messenger_arrived(50., true));
        let mut courier = Recruit::new(Class::Messenger, [0.; 3]);
        courier.owner = Some([1; 16]);
        for phase in [
            MessengerPhase::Outbound,
            MessengerPhase::Waiting,
            MessengerPhase::Answering,
            MessengerPhase::Returning,
        ] {
            courier.mission = Some(Mission::Messenger {
                recipient: [2; 16],
                delivery: Delivery::Message("hello".to_string()),
                seconds: 30,
                phase,
            });
            courier.listening = true;
            assert!(!courier.listens_to_owner());
            let saved = Recruit::decode(&courier.encode()).unwrap();
            assert!(!saved.listens_to_owner());
        }
        courier.mission = None;
        assert!(courier.listens_to_owner());
    }

    #[test]
    fn only_an_opened_unexpired_delivery_observes_the_recipient() {
        let recipient = [7; 16];
        let observe = || Some((recipient, [3.25, 5.5, -4.0], 1.5));
        let expected = [3.25_f64, 7.0, -4.0].map(f64::to_bits);
        assert_eq!(
            answering_eyes(MessengerPhase::Answering, 2, recipient, observe)
                .map(|p| p.map(f64::to_bits)),
            Some(expected)
        );
        let lookups = std::cell::Cell::new(0);
        let unexpected = || {
            lookups.set(lookups.get() + 1);
            observe()
        };
        for phase in [
            MessengerPhase::Waiting,
            MessengerPhase::Outbound,
            MessengerPhase::Returning,
        ] {
            assert!(answering_eyes(phase, 100, recipient, unexpected).is_none());
        }
        for seconds in [0, 1] {
            assert!(
                answering_eyes(MessengerPhase::Answering, seconds, recipient, unexpected).is_none()
            );
        }
        assert_eq!(lookups.get(), 0);
    }

    #[test]
    fn answering_gaze_rejects_unavailable_wrong_identity_and_invalid_poses() {
        let recipient = [7; 16];
        assert!(answering_eyes(MessengerPhase::Answering, 100, recipient, || None).is_none());
        assert!(
            answering_eyes(MessengerPhase::Answering, 100, recipient, || Some((
                [8; 16], [0.0; 3], 1.5
            )))
            .is_none()
        );
        for (position, height) in [
            ([f64::NAN, 0.0, 0.0], 1.5),
            ([0.0; 3], f64::INFINITY),
            ([0.0; 3], -1.0),
            ([0.0, f64::MAX, 0.0], f64::MAX),
        ] {
            assert!(
                answering_eyes(MessengerPhase::Answering, 100, recipient, || Some((
                    recipient, position, height
                )))
                .is_none()
            );
        }
    }

    #[test]
    fn player_reports_use_block_bearings_and_truncated_three_dimensional_range() {
        let origin = Pos::from_coords([1031.5, 101., 1025.5]);
        // Continuous deltas would give 21 east instead of 20 southeast.
        assert_eq!(
            scout_observation(origin, Pos::from_coords([1050.98, 101., 1033.01])),
            (20, "southeast")
        );
        // Same block despite different entity positions; no negative zero.
        assert_eq!(
            scout_observation(origin, Pos::from_coords([1031.01, 101.99, 1025.01])),
            (0, "east")
        );
        assert_eq!(
            scout_observation(
                Pos::from_coords([-0.1, 100., -0.1]),
                Pos::from_coords([1.99, 104., -3.99])
            ),
            (5, "northeast")
        );
    }

    #[test]
    fn troop_reports_cast_the_mean_after_summing_raw_positions() {
        let block = scout_group_block([-5.8, 203.4, 1.8], 2);
        assert_eq!((block.x, block.y, block.z), (-2, 101, 0));
    }
}
