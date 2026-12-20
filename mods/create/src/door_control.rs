//! DoorControlBehaviour for train stations and elevator contacts.
use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

use fastnbt::Value;
use moddedmc_api::{
    Menu, MenuButton, Player, Pos,
    content::{EntitySnapshot, UNLOADED_STATE, World},
    interaction::{BlockUseResult, UseBlock},
};
use serde::{Deserialize, Serialize};

use crate::{CONTENT, DIRECTIONS, contraption::PaletteEntry, kinetics::face_axis};

const PREFIX: &str = "create:door_control/";
const SESSION_TICKS: u64 = 1200;
const FIELD: &str = "DoorControl";
const SHORT_NAME: &str = "ShortName";
const LONG_NAME: &str = "LongName";
const CONTROLLERS: [&str; 2] = ["create:track_station", "create:elevator_contact"];

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub(crate) enum DoorControl {
    #[default]
    All,
    North,
    East,
    South,
    West,
    None,
}

impl DoorControl {
    const VALUES: [Self; 6] = [
        Self::All,
        Self::North,
        Self::East,
        Self::South,
        Self::West,
        Self::None,
    ];

    const fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::North => "North",
            Self::East => "East",
            Self::South => "South",
            Self::West => "West",
            Self::None => "None",
        }
    }

    pub(crate) fn matches(self, face: u8) -> bool {
        match self {
            Self::All => true,
            Self::North => face == 2,
            Self::East => face == 5,
            Self::South => face == 3,
            Self::West => face == 4,
            Self::None => false,
        }
    }

    pub(crate) fn at(world: World<'_>, pos: Pos, expected: &str) -> Option<Self> {
        let (_, controller) = controller_at(world, pos)?;
        if controller != expected {
            return None;
        }
        Some(mode(world.entity(pos).as_deref()))
    }
}

fn mode(bytes: Option<&[u8]>) -> DoorControl {
    bytes
        .and_then(|bytes| fastnbt::from_bytes::<HashMap<String, Value>>(bytes).ok())
        .and_then(|nbt| fastnbt::from_value(nbt.get(FIELD)?).ok())
        .unwrap_or_default()
}

fn controller_at(world: World<'_>, pos: Pos) -> Option<(u32, String)> {
    let mut state = [UNLOADED_STATE];
    if !world.read(&[pos], &mut state) || state[0] == UNLOADED_STATE {
        return None;
    }
    let state = state[0];
    let entry = PaletteEntry::parse(&CONTENT.get()?.describe_state(state)?);
    CONTROLLERS
        .contains(&entry.name.as_str())
        .then_some((state, entry.name))
}

pub(crate) fn sync_adjacent(world: World<'_>, pos: Pos, axis: u8, open: bool) {
    let mut state = [UNLOADED_STATE];
    if !world.read(&[pos], &mut state) || state[0] == UNLOADED_STATE {
        return;
    }
    let Some(selector) = CONTENT
        .get()
        .and_then(|content| content.describe_state(state[0]))
    else {
        return;
    };
    let entry = PaletteEntry::parse(&selector);
    if let Some(facing) = entry.properties.get("facing")
        && DIRECTIONS
            .iter()
            .position(|direction| *direction == facing)
            .is_some_and(|face| face_axis(face as u8) == axis)
    {
        world.set_door_open(pos, open);
    }
}

struct Session {
    nonce: u64,
    actor: i32,
    expires: u64,
    dimension: String,
    pos: Pos,
    controller: String,
    data: EntitySnapshot,
}

static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);
static SESSIONS: LazyLock<Mutex<HashMap<String, Session>>> = LazyLock::new(Mutex::default);

#[derive(Deserialize)]
struct ContactNames {
    short: String,
    long: String,
    doors: usize,
}

fn valid_name(name: &str, max_length: usize) -> bool {
    name.encode_utf16().count() <= max_length && !name.chars().any(char::is_control)
}

pub(crate) fn use_block(context: &UseBlock<'_>) -> Option<BlockUseResult> {
    let (state, controller) = controller_at(context.world, context.position)?;
    let from_station = controller == CONTROLLERS[0];
    if state != context.state || context.sneaking || !context.main_hand {
        return None;
    }
    let wrench = context.with_item
        && context
            .stack
            .read()
            .and_then(|bytes| fastnbt::from_bytes::<HashMap<String, Value>>(&bytes).ok())
            .is_some_and(|stack| stack.get("id") == Some(&Value::String("create:wrench".into())));
    // Stations keep their boarding action. Contacts leave the wrench to normal rotation.
    if from_station != wrench {
        return None;
    }
    show_controls(context, controller)
}

/// The station has already matched its registered state and linked rail target.
/// Reuse the same player- and incarnation-bound controls as its wrench.
pub(crate) fn open_station(context: &UseBlock<'_>) -> Option<BlockUseResult> {
    show_controls(context, CONTROLLERS[0].to_owned())
}

fn show_controls(context: &UseBlock<'_>, controller: String) -> Option<BlockUseResult> {
    let from_station = controller == CONTROLLERS[0];
    let Some(entity) = context.player.filter(|player| player.may_build()) else {
        return Some(BlockUseResult::Fail);
    };
    let (Some(player), Some(dimension), Some(data)) = (
        entity.as_player(),
        context.world.dimension_id(),
        context.world.entity_snapshot(context.position),
    ) else {
        return Some(BlockUseResult::Fail);
    };
    let now = moddedmc_api::tick_count();
    let nonce = NEXT_SESSION.fetch_add(1, Ordering::Relaxed);
    let current = mode(Some(&data.nbt));
    let mut buttons: Vec<_> = DoorControl::VALUES
        .into_iter()
        .enumerate()
        .map(|(index, mode)| MenuButton {
            label: mode.label().into(),
            tooltip: String::new(),
            action: format!("{PREFIX}{nonce}/{index}"),
        })
        .collect();
    if from_station {
        if let Some(editor) = crate::trains::train_names::button(
            &player,
            context.world,
            context.position,
            entity.id(),
            data.incarnation,
            &buttons,
        ) {
            buttons.extend(editor);
        }
    } else {
        let nbt = fastnbt::from_bytes::<HashMap<String, Value>>(&data.nbt).ok()?;
        let name = |key| match nbt.get(key) {
            Some(Value::String(value)) => value.as_str(),
            _ => "",
        };
        let action = format!("{PREFIX}{nonce}/edit");
        buttons.push(MenuButton {
            label: String::new(),
            action: "moddedmc:pack_screen".into(),
            tooltip: serde_json::json!({
                "id": "create:elevator_contact",
                "state": {
                    "title": "Elevator Contact",
                    "short": name(SHORT_NAME), "long": name(LONG_NAME),
                    "doors": DoorControl::VALUES.iter().position(|mode| *mode == current),
                    "apply": action,
                },
                "actions": {(action.clone()): true},
                "free_text_actions": [action]
            })
            .to_string(),
        });
    }
    {
        let mut sessions = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
        sessions.retain(|_, session| session.expires > now);
        sessions.insert(
            player.name().into(),
            Session {
                nonce,
                actor: entity.id(),
                expires: now.saturating_add(SESSION_TICKS),
                dimension: dimension.into(),
                pos: context.position,
                controller,
                data,
            },
        );
    }
    player.show_menu(&Menu {
        title: if from_station
            && crate::trains::station::assembly_mode(context.world, context.position) == Some(true)
        {
            "Train Assembly"
        } else {
            "Door Control"
        }
        .into(),
        body: format!("Current setting: {}", current.label()),
        buttons,
    });
    Some(BlockUseResult::Success)
}

pub(crate) fn click(player: &Player<'_>, action: &str) {
    let Some((nonce, operation)) = action
        .strip_prefix(PREFIX)
        .and_then(|action| action.split_once('/'))
        .and_then(|(nonce, operation)| Some((nonce.parse::<u64>().ok()?, operation)))
    else {
        return;
    };
    let names = match operation.strip_prefix("edit/") {
        Some(payload) => {
            let Ok(names) = serde_json::from_str::<ContactNames>(payload) else {
                return;
            };
            if !valid_name(&names.short, 4) || !valid_name(&names.long, 30) {
                return;
            }
            Some(names)
        }
        None => None,
    };
    let Some(index) = names
        .as_ref()
        .map(|names| names.doors)
        .or_else(|| operation.parse::<usize>().ok())
    else {
        return;
    };
    let Some(setting) = DoorControl::VALUES.get(index) else {
        return;
    };
    let session = {
        let mut sessions = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
        if sessions
            .get(player.name())
            .is_none_or(|session| session.nonce != nonce)
        {
            return;
        }
        sessions.remove(player.name())
    };
    let Some(session) = session.filter(|session| session.expires > moddedmc_api::tick_count())
    else {
        return;
    };
    let applied = player
        .with_entity_context(|world, entity| {
            let at = player.position();
            let pos = session.pos;
            let distance = [
                at.x - f64::from(pos.x) - 0.5,
                at.y + 1.62 - f64::from(pos.y) - 0.5,
                at.z - f64::from(pos.z) - 0.5,
            ];
            if entity.id() != session.actor
                || !entity.may_build()
                || world.dimension_id() != Some(session.dimension.as_str())
                || controller_at(world, pos)
                    .is_none_or(|(_, controller)| controller != session.controller)
            {
                return false;
            }
            let contact = session.controller == CONTROLLERS[1];
            if names.is_some() && !contact {
                return false;
            }
            let too_far = if contact {
                let eye_height = entity.eye_height().unwrap_or(1.62);
                let reach = entity
                    .attribute_value("minecraft:block_interaction_range")
                    .unwrap_or(4.5)
                    + 20.0;
                let [dx, dy, dz] = distance;
                let squared = [dx, dy + eye_height - 1.62, dz]
                    .into_iter()
                    .map(|offset| (offset.abs() - 0.5).max(0.0).powi(2))
                    .sum::<f64>();
                squared >= reach * reach
            } else {
                distance.into_iter().map(|n| n * n).sum::<f64>() > 36.0
            };
            if too_far {
                return false;
            }
            let Some(before) = world.entity_snapshot(pos) else {
                return false;
            };
            if before.incarnation != session.data.incarnation {
                return false;
            }
            let expected = if contact {
                let Ok(original) = fastnbt::from_bytes::<HashMap<String, Value>>(&session.data.nbt)
                else {
                    return false;
                };
                let Ok(live) = fastnbt::from_bytes::<HashMap<String, Value>>(&before.nbt) else {
                    return false;
                };
                if [FIELD, SHORT_NAME, LONG_NAME]
                    .iter()
                    .any(|key| original.get(*key) != live.get(*key))
                {
                    return false;
                }
                before
            } else {
                EntitySnapshot {
                    state: before.state,
                    ..session.data
                }
            };
            let Ok(mut nbt) = fastnbt::from_bytes::<HashMap<String, Value>>(&expected.nbt) else {
                return false;
            };
            let Ok(value) = fastnbt::to_value(*setting) else {
                return false;
            };
            nbt.insert(FIELD.into(), value);
            if let Some(names) = &names {
                nbt.insert(SHORT_NAME.into(), Value::String(names.short.clone()));
                nbt.insert(LONG_NAME.into(), Value::String(names.long.clone()));
            }
            fastnbt::to_bytes(&nbt).is_ok_and(|bytes| world.compare_entity(pos, &expected, &bytes))
        })
        .unwrap_or(false);
    if applied && names.is_none() {
        player.action_bar(&format!("Door Control: {}", setting.label()));
    }
}
