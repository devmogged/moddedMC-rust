//! Persistent companion missions, exposed through stock-client commands.
use std::collections::BTreeMap;

use moddedmc_api::{
    Command,
    commands::{Argument, Commands},
    content::World,
    entities::{ENTITY_ALIVE, Entity},
};

use crate::{
    ENTITIES, MOB_AI, MOBS, ai,
    model::{Aggression, Class, Order, Recruit},
};

pub(crate) const SCOUT_START: u64 = 901;
pub(crate) const SCOUT_STOP: u64 = 902;
pub(crate) const SEND: u64 = 903;
pub(crate) const CANCEL: u64 = 904;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Mission {
    Scout {
        seconds: u8,
    },
    Messenger {
        recipient: [u8; 16],
        text: String,
        seconds: u16,
        returning: bool,
    },
}

impl Mission {
    pub(crate) fn encode(&self, out: &mut Vec<u8>) {
        match self {
            Self::Scout { seconds } => out.extend_from_slice(&[0, *seconds]),
            Self::Messenger {
                recipient,
                text,
                seconds,
                returning,
            } => {
                out.extend_from_slice(&[1, u8::from(*returning)]);
                out.extend_from_slice(&seconds.to_le_bytes());
                out.extend_from_slice(recipient);
                out.extend_from_slice(text.as_bytes());
            }
        }
    }

    pub(crate) fn decode(class: Class, owner: [u8; 16], bytes: &[u8]) -> Option<Self> {
        match (class, bytes) {
            (Class::Scout, [0, seconds]) if *seconds <= 60 => {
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
                    text: text.to_owned(),
                    seconds,
                    returning: *returning == 1,
                })
            }
            _ => None,
        }
    }
}

fn valid_message(text: &str) -> bool {
    !text.trim().is_empty() && text.len() <= 256 && !text.chars().any(char::is_control)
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
    let text = if tag == SEND {
        if !commands.select(&command, "recipient", Argument::Player, |_, e, _| {
            recipient = mobs.uuid(e);
        }) {
            return 0;
        }
        commands
            .string(&command, "message")
            .filter(|s| valid_message(s))
    } else {
        None
    };
    let changed = player
        .with_entity_context(|world, sender| {
            let owner = mobs.uuid(sender)?;
            let id = mobs.by_uuid(world, &recruit)?;
            let center = sender.view()?.position;
            entities.with_entity(world, id, |mob| {
                let Some(mut state) = ai::state(mob) else {
                    return false;
                };
                if state.owner != Some(owner)
                    || mob.flags() & ENTITY_ALIVE == 0
                    || mob
                        .view()
                        .is_none_or(|v| distance(center, v.position) > 64.0)
                {
                    return false;
                }
                match (tag, state.class) {
                    (SCOUT_START, Class::Scout) => {
                        state.mission = Some(Mission::Scout { seconds: 0 })
                    }
                    (SCOUT_STOP, Class::Scout) => state.mission = None,
                    (SEND, Class::Messenger) if state.mission.is_none() => {
                        let (Some(recipient), Some(text)) = (recipient, text.as_ref()) else {
                            return false;
                        };
                        if recipient == owner || mobs.by_uuid(world, &recipient).is_none() {
                            return false;
                        }
                        state.anchor = mob.view().map_or(center, |v| v.position);
                        state.order = Order::Hold;
                        state.aggression = Aggression::Passive;
                        state.move_target = None;
                        state.mission = Some(Mission::Messenger {
                            recipient,
                            text: text.clone(),
                            seconds: 300,
                            returning: false,
                        });
                    }
                    (CANCEL, Class::Messenger) => {
                        let Some(Mission::Messenger {
                            returning, seconds, ..
                        }) = state.mission.as_mut()
                        else {
                            return false;
                        };
                        *returning = true;
                        *seconds = 300;
                    }
                    _ => return false,
                }
                mobs.set_state(mob, &state.encode())
            })
        })
        .flatten()
        .unwrap_or(false);
    command.reply(if changed { "Companion mission updated" } else { "Select your own nearby companion and a valid mission (message: 1–256 bytes, same dimension)" });
    i32::from(changed)
}

fn direction(from: [f64; 3], to: [f64; 3]) -> &'static str {
    let angle = (to[2] - from[2]).atan2(to[0] - from[0]).to_degrees();
    let index = ((angle / 45.0).round() as i32).rem_euclid(8) as usize;
    [
        "east",
        "southeast",
        "south",
        "southwest",
        "west",
        "northwest",
        "north",
        "northeast",
    ][index]
}

fn report(world: World<'_>, mob: Entity<'_>, state: &Recruit, owner: [u8; 16]) {
    let (Some(mobs), Some(entities), Some(view)) = (MOBS.get(), ENTITIES.get(), mob.view()) else {
        return;
    };
    let Some(owner_id) = mobs.by_uuid(world, &owner) else {
        return;
    };
    if state.aggression == Aggression::Passive {
        return;
    }
    let factions = std::cell::OnceCell::new();
    let center = view.position;
    let eye = [center[0], center[1] + 1.5, center[2]];
    let mut players = BTreeMap::new();
    let mut troops = BTreeMap::new();
    for id in entities.entities_matching(
        world,
        center.map(|v| v - 200.),
        center.map(|v| v + 200.),
        mob.id(),
        0,
    ) {
        if !ai::target_allowed(state, world, id, false, &factions) {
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
            let target_owner = if is_player {
                mobs.uuid(e)
            } else {
                other.as_ref().and_then(|r| r.owner)
            };
            let team = target_owner
                .and_then(|uuid| factions.get()?.as_ref()?.team_of(uuid).map(str::to_owned));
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
            if !ai::line_of_sight(world, eye, [p[0], p[1] + 1.5, p[2]]) {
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
            let _ = mobs.message(
                recipient,
                &format!(
                    "Scout: {label}, {count} recruits, {:.0} blocks {}",
                    distance(center, *p),
                    direction(center, *p)
                ),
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
        for (team, (n, p)) in groups {
            let p = p.map(|v| v / f64::from(n));
            let _ = mobs.message(
                recipient,
                &format!(
                    "Scout: {n} recruits ({}) {:.0} blocks {}",
                    team.as_deref().unwrap_or("No Team"),
                    distance(center, p),
                    direction(center, p)
                ),
                false,
            );
        }
    });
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
                seconds: if seconds <= 1 { 60 } else { seconds - 1 },
            });
            if mobs.set_state(mob, &state.encode()) && seconds <= 1 {
                report(world, mob, &state, owner);
            }
        }
        Some(Mission::Messenger {
            recipient,
            text,
            seconds,
            returning,
        }) => {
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
            let destination = if returning {
                position.unwrap_or(state.anchor)
            } else if let Some(p) = position {
                p
            } else {
                state.mission = Some(Mission::Messenger {
                    recipient,
                    text,
                    seconds: 300,
                    returning: true,
                });
                let _ = mobs.set_state(mob, &state.encode());
                return;
            };
            let arrived = distance(view.position, destination) <= 7.0;
            if returning && (arrived || seconds == 0) {
                state.order = if position.is_some() {
                    Order::Follow
                } else {
                    Order::Hold
                };
                state.anchor = view.position;
                state.move_target = None;
                if mobs.set_state(mob, &state.encode()) {
                    ai.stop(mob);
                }
                return;
            }
            if !returning && ((arrived && seconds <= 290) || seconds == 0) {
                state.mission = Some(Mission::Messenger {
                    recipient,
                    text: text.clone(),
                    seconds: 300,
                    returning: true,
                });
                if mobs.set_state(mob, &state.encode())
                    && arrived
                    && let Some(id) = target_id
                {
                    let sender = mobs
                        .by_uuid(world, &owner)
                        .and_then(|id| {
                            entities
                                .with_entity(world, id, |e| e.display_name())
                                .flatten()
                        })
                        .unwrap_or_else(|| "Recruit owner".into());
                    let _ = entities.with_entity(world, id, |e| {
                        mobs.message(e, &format!("Messenger from {sender}: {text}"), false)
                    });
                }
                return;
            }
            // The source teleports close to the recipient, then approaches on foot.
            // Fall back to loaded navigation when there is no safe landing.
            let seconds = seconds.saturating_sub(1);
            if (returning && seconds == 299 || !returning && seconds == 290)
                && !arrived
                && let Some(landing) = landing_near(world, destination)
            {
                mob.set_position(landing);
            }
            if returning || seconds <= 290 {
                let _ = ai.walk_to(mob, destination, 1.1);
            }
            state.mission = Some(Mission::Messenger {
                recipient,
                text,
                seconds,
                returning,
            });
            let _ = mobs.set_state(mob, &state.encode());
        }
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mission_roundtrip_and_validation() {
        let mut scout = Recruit::new(Class::Scout, [0.; 3]);
        assert!(scout.hire([1; 16], [0.; 3]));
        scout.mission = Some(Mission::Scout { seconds: 60 });
        assert_eq!(Recruit::decode(&scout.encode()), Some(scout.clone()));
        assert!(Mission::decode(Class::Scout, [1; 16], &[0, 61]).is_none());
        let mut messenger = Recruit::new(Class::Messenger, [0.; 3]);
        assert!(messenger.hire([1; 16], [0.; 3]));
        messenger.mission = Some(Mission::Messenger {
            recipient: [2; 16],
            text: "Hello".into(),
            seconds: 300,
            returning: false,
        });
        assert_eq!(Recruit::decode(&messenger.encode()), Some(messenger));
        assert!(!valid_message("bad\nmessage"));
        assert_eq!(direction([0.; 3], [-1., 0., -1.]), "northwest");
    }
}
