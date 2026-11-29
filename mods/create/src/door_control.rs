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
    expires: u64,
    dimension: String,
    pos: Pos,
    controller: String,
    data: EntitySnapshot,
}

static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);
static SESSIONS: LazyLock<Mutex<HashMap<String, Session>>> = LazyLock::new(Mutex::default);

pub(crate) fn use_block(context: &UseBlock<'_>) -> Option<BlockUseResult> {
    let (state, controller) = controller_at(context.world, context.position)?;
    let from_station = controller == CONTROLLERS[0];
    if state != context.state || context.sneaking || !context.main_hand {
        return None;
    }
    if from_station {
        // Empty-hand station use still boards and toggles assembly mode.
        let wrench = context
            .stack
            .read()
            .and_then(|bytes| fastnbt::from_bytes::<HashMap<String, Value>>(&bytes).ok())
            .is_some_and(|stack| stack.get("id") == Some(&Value::String("create:wrench".into())));
        if !context.with_item || !wrench {
            return None;
        }
    } else if context.with_item {
        return (context.stack.count() == 0).then_some(BlockUseResult::TryEmptyHand);
    }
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
    {
        let mut sessions = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
        sessions.retain(|_, session| session.expires > now);
        sessions.insert(
            player.name().into(),
            Session {
                nonce,
                expires: now.saturating_add(SESSION_TICKS),
                dimension: dimension.into(),
                pos: context.position,
                controller,
                data,
            },
        );
    }
    player.show_menu(&Menu {
        title: "Door Control".into(),
        body: format!("Current setting: {}", current.label()),
        buttons: DoorControl::VALUES
            .into_iter()
            .enumerate()
            .map(|(index, mode)| MenuButton {
                label: mode.label().into(),
                tooltip: String::new(),
                action: format!("{PREFIX}{nonce}/{index}"),
            })
            .collect(),
    });
    Some(BlockUseResult::Success)
}

pub(crate) fn click(player: &Player<'_>, action: &str) {
    let Some((nonce, index)) = action
        .strip_prefix(PREFIX)
        .and_then(|action| action.split_once('/'))
        .and_then(|(nonce, index)| {
            Some((nonce.parse::<u64>().ok()?, index.parse::<usize>().ok()?))
        })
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
            if !entity.may_build()
                || world.dimension_id() != Some(session.dimension.as_str())
                || distance.into_iter().map(|n| n * n).sum::<f64>() > 36.0
                || controller_at(world, pos)
                    .is_none_or(|(_, controller)| controller != session.controller)
            {
                return false;
            }
            let Some(before) = world.entity_snapshot(pos) else {
                return false;
            };
            if before.incarnation != session.data.incarnation {
                return false;
            }
            let expected = EntitySnapshot {
                state: before.state,
                ..session.data
            };
            let Ok(mut nbt) = fastnbt::from_bytes::<HashMap<String, Value>>(&expected.nbt) else {
                return false;
            };
            let Ok(value) = fastnbt::to_value(*setting) else {
                return false;
            };
            nbt.insert(FIELD.into(), value);
            fastnbt::to_bytes(&nbt).is_ok_and(|bytes| world.compare_entity(pos, &expected, &bytes))
        })
        .unwrap_or(false);
    if applied {
        player.action_bar(&format!("Door Control: {}", setting.label()));
    }
}
