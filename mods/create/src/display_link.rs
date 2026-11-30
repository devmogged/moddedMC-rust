//! Create 6.0.10 Display Link: target selection, source configuration and refresh.
use std::{
    collections::{HashMap, HashSet},
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use crate::{
    CONTENT, DIRECTIONS, StateIds,
    belt_tunnel::{read, shift},
    filtering::Compound,
};
use fastnbt::{IntArray, Value};
use moddedmc_api::{
    Menu, MenuButton, Player, Pos, RegistrationError, Registry,
    content::{self, Block, BlockUpdate, Content, ContentEvent, Placement, ShapeBox, State, World},
    entities::Entity,
    interaction::{BlockUseResult, UseBlock, UseOnBlock, UseResult},
};
use serde::{Deserialize, Serialize};

pub(crate) const ID: &str = "create:display_link";
const RANGE: i64 = 64;
const PREFIX: &str = "create:display_link/";
const REFRESH: u64 = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Link {
    facing: u8,
    powered: bool,
}
impl Link {
    fn all() -> impl Iterator<Item = Self> {
        (0..6).flat_map(|facing| [false, true].map(move |powered| Self { facing, powered }))
    }
    fn props(self) -> String {
        format!(
            "facing={},powered={}",
            DIRECTIONS[self.facing as usize], self.powered
        )
    }
    fn id(self, content: Content) -> Option<u32> {
        content.state(&format!("{ID}[{}]", self.props()))
    }
    fn rotations(self) -> (i16, i16) {
        [(180, 0), (0, 0), (90, 0), (90, 180), (90, 270), (90, 90)][self.facing as usize]
    }
    fn shape(self) -> [ShapeBox; 2] {
        [([1, 0, 1], [15, 6, 15]), ([3, 5, 3], [13, 9, 13])].map(|(min, max)| {
            let (a, b) = match self.facing {
                0 => ([min[0], 16 - max[1], min[2]], [max[0], 16 - min[1], max[2]]),
                1 => (min, max),
                2 => ([min[0], min[2], 16 - max[1]], [max[0], max[2], 16 - min[1]]),
                3 => ([min[0], min[2], min[1]], [max[0], max[2], max[1]]),
                4 => ([16 - max[1], min[0], min[2]], [16 - min[1], max[0], max[2]]),
                _ => ([min[1], min[0], min[2]], [max[1], max[0], max[2]]),
            };
            ShapeBox { min: a, max: b }
        })
    }
}
pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let rows: Vec<_> = Link::all().map(|s| (s, s.props(), s.shape())).collect();
    let states: Vec<_> = rows
        .iter()
        .map(|(s, properties, shape)| {
            let (x, y) = s.rotations();
            State {
                properties,
                physical: "minecraft:iron_chain[axis=y,waterlogged=false]",
                model: "",
                rotating_model: if s.powered {
                    "create:block/display_link/block_powered"
                } else {
                    "create:block/display_link/block"
                },
                x: 0,
                y: 0,
                orientation: crate::directed_detector::orientation(x, y),
                shape,
            }
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Display Link",
            entity: ID,
            item_model: "create:item/display_link",
            states: &states,
        },
        Some(crate::placed_state),
    )
}
pub(crate) fn add_states(content: Content, states: &mut StateIds) {
    for s in Link::all() {
        states.add(content, ID, &s.props(), None);
        if let Some(id) = s.id(content) {
            states.display_links.insert(id, s);
        }
    }
}
fn powered(world: World<'_>, pos: Pos, facing: u8) -> bool {
    (0..6).any(|d| d != facing ^ 1 && world.signal(shift(pos, d), d) > 0)
}
pub(crate) fn place(args: Placement<'_>) -> Option<u32> {
    if args.face >= 6 {
        return None;
    }
    // The host passes the face pointing toward the clicked support.
    let facing = args.face ^ 1;
    Link {
        facing,
        powered: powered(args.world, args.position, facing),
    }
    .id(*CONTENT.get()?)
}
fn delta(a: Pos, b: Pos) -> Option<[i32; 3]> {
    Some([
        a.x.checked_sub(b.x)?,
        a.y.checked_sub(b.y)?,
        a.z.checked_sub(b.z)?,
    ])
}
fn within(offset: [i32; 3]) -> bool {
    offset != [0; 3]
        && offset.iter().all(|v| i64::from(*v).abs() < RANGE)
        && offset.iter().map(|v| i64::from(*v).pow(2)).sum::<i64>() < RANGE * RANGE
}
fn target(pos: Pos, offset: [i32; 3]) -> Option<Pos> {
    Some(Pos {
        x: pos.x.checked_add(offset[0])?,
        y: pos.y.checked_add(offset[1])?,
        z: pos.z.checked_add(offset[2])?,
    })
}
#[derive(Serialize, Deserialize)]
struct Selection {
    dimension: String,
    pos: [i32; 3],
}
#[derive(Default)]
pub(crate) struct Active {
    links: HashMap<Pos, u64>,
    dirty: HashSet<Pos>,
}
type Pending = HashMap<(usize, i32, Pos), ([i32; 3], u64)>;
static PENDING: LazyLock<Mutex<Pending>> = LazyLock::new(Mutex::default);

pub(crate) fn pre_use(ctx: &mut UseOnBlock<'_>) -> Option<UseResult> {
    if ctx.item != ID {
        return None;
    }
    let Some(player) = ctx.player.filter(|p| p.may_build()) else {
        return Some(UseResult::Fail);
    };
    let Some(dimension) = ctx.world.dimension_id() else {
        return Some(UseResult::Fail);
    };
    let selected = ctx
        .stack
        .data()
        .and_then(|b| serde_json::from_slice::<Selection>(&b).ok());
    if let Some(selected) = selected {
        if ctx.sneaking {
            return Some(if ctx.stack.set_data(&[]) {
                ctx.action_bar("Display Link target cleared");
                UseResult::Success
            } else {
                UseResult::Fail
            });
        }
        let Some(states) = crate::states() else {
            return Some(UseResult::Fail);
        };
        if ctx.face >= 6 {
            return Some(UseResult::Fail);
        }
        let pos = if states.replaceable.contains(&read(ctx.world, ctx.position)) {
            ctx.position
        } else {
            shift(ctx.position, ctx.face)
        };
        let [x, y, z] = selected.pos;
        let Some(offset) = delta(Pos { x, y, z }, pos).filter(|o| within(*o)) else {
            ctx.action_bar("Display Link target is too far away");
            return Some(UseResult::Fail);
        };
        if selected.dimension != dimension {
            return Some(UseResult::Fail);
        }
        if !states.replaceable.contains(&read(ctx.world, pos)) {
            return Some(UseResult::Fail);
        }
        let now = moddedmc_api::tick_count();
        let mut pending = PENDING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        pending.retain(|_, (_, expires)| *expires > now);
        pending.insert(
            (ctx.world.id(), player.id(), pos),
            (offset, now.saturating_add(20)),
        );
        // Placement itself is delegated to the host's usual collision and permission checks.
        return Some(UseResult::Pass);
    }
    let selection = Selection {
        dimension: dimension.into(),
        pos: [ctx.position.x, ctx.position.y, ctx.position.z],
    };
    let Ok(bytes) = serde_json::to_vec(&selection) else {
        return Some(UseResult::Fail);
    };
    Some(if ctx.stack.set_data(&bytes) {
        ctx.action_bar("Display Link target selected");
        UseResult::Success
    } else {
        UseResult::Fail
    })
}
pub(crate) fn player_placed(world: World<'_>, player: Entity<'_>, pos: Pos, state: u32) {
    if !crate::states().is_some_and(|s| s.display_links.contains_key(&state)) {
        return;
    }
    let Some((offset, expires)) = PENDING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(&(world.id(), player.id(), pos))
    else {
        return;
    };
    if expires <= moddedmc_api::tick_count() {
        return;
    }
    let Some(before) = world.entity_snapshot(pos) else {
        return;
    };
    let Ok(mut fields) = fastnbt::from_bytes::<Compound>(&before.nbt) else {
        return;
    };
    fields.insert(
        "TargetOffset".into(),
        Value::IntArray(IntArray::new(offset.to_vec())),
    );
    fields.insert("TargetLine".into(), Value::Int(0));
    if let Ok(bytes) = fastnbt::to_bytes(&fields) {
        world.compare_entity(pos, &before, &bytes);
    }
}
fn offset(fields: &Compound) -> Option<[i32; 3]> {
    let Value::IntArray(a) = fields.get("TargetOffset")? else {
        return None;
    };
    let offset: [i32; 3] = (&a[..]).try_into().ok()?;
    within(offset).then_some(offset)
}
fn target_lines(world: World<'_>, states: &StateIds, pos: Pos) -> Option<i32> {
    if states.nixies.contains_key(&read(world, pos)) {
        return Some(1);
    }
    crate::display_board::target_lines(world, states, pos)
}
fn source_id(world: World<'_>, states: &StateIds, pos: Pos) -> Option<&'static str> {
    let id = read(world, pos);
    if states.nixies.contains_key(&id) {
        return Some("create:nixie_tube");
    }
    let content = *CONTENT.get()?;
    let desc = content.describe_state(id)?;
    if desc.split('[').next() == Some("minecraft:target") {
        return Some("create:redstone_power");
    }
    None
}
fn source_text(world: World<'_>, states: &StateIds, pos: Pos, source: &str) -> Option<String> {
    if source_id(world, states, pos) != Some(source) {
        return None;
    }
    match source {
        "create:redstone_power" => {
            let desc = CONTENT.get()?.describe_state(read(world, pos))?;
            let block_power = desc
                .split_once('[')
                .and_then(|(_, props)| {
                    props
                        .trim_end_matches(']')
                        .split(',')
                        .find_map(|p| p.strip_prefix("power=")?.parse::<u8>().ok())
                })
                .unwrap_or(0);
            Some(
                serde_json::to_string(
                    &block_power
                        .max(world.best_neighbor_signal(pos))
                        .min(15)
                        .to_string(),
                )
                .ok()?,
            )
        }
        "create:nixie_tube" => crate::nixie_tube::source_text(world, pos),
        _ => None,
    }
}
struct Session {
    nonce: u64,
    dimension: String,
    pos: Pos,
    incarnation: u64,
    source: &'static str,
    lines: i32,
    expires: u64,
}
static SESSIONS: LazyLock<Mutex<HashMap<String, Session>>> = LazyLock::new(Mutex::default);
static NONCE: AtomicU64 = AtomicU64::new(1);
pub(crate) fn use_block(ctx: &mut UseBlock<'_>) -> Option<BlockUseResult> {
    let states = crate::states()?;
    let link = states.display_links.get(&ctx.state)?;
    if ctx.sneaking || !ctx.main_hand {
        return None;
    }
    if ctx
        .stack
        .read()
        .and_then(|b| fastnbt::from_bytes::<Value>(&b).ok())
        .as_ref()
        .and_then(crate::processing_recipes::item_id)
        == Some(crate::WRENCH)
    {
        return None;
    }
    let Some(player) = ctx
        .player
        .filter(|p| p.may_build())
        .and_then(|p| p.as_player())
    else {
        return Some(BlockUseResult::Fail);
    };
    let before = ctx.world.entity_snapshot(ctx.position)?;
    let fields = fastnbt::from_bytes::<Compound>(&before.nbt).ok()?;
    let Some(dest) = offset(&fields).and_then(|o| target(ctx.position, o)) else {
        player.action_bar("Display Link has no target");
        return Some(BlockUseResult::Success);
    };
    let Some(lines) = target_lines(ctx.world, states, dest) else {
        player.action_bar("No supported Display Target");
        return Some(BlockUseResult::Success);
    };
    let Some(source) = source_id(ctx.world, states, shift(ctx.position, link.facing ^ 1)) else {
        player.action_bar("No supported Display Source");
        return Some(BlockUseResult::Success);
    };
    let nonce = NONCE.fetch_add(1, Ordering::Relaxed);
    let now = moddedmc_api::tick_count();
    let mut sessions = SESSIONS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    sessions.retain(|_, s| s.expires > now);
    sessions.insert(
        player.name().into(),
        Session {
            nonce,
            dimension: ctx.world.dimension_id()?.into(),
            pos: ctx.position,
            incarnation: before.incarnation,
            source,
            lines,
            expires: now.saturating_add(1200),
        },
    );
    drop(sessions);
    let name = if source == "create:redstone_power" {
        "Redstone Power"
    } else {
        "Nixie Tube"
    };
    player.show_menu(&Menu {
        title: "Display Link".into(),
        body: "Select a source and target line".into(),
        buttons: (0..lines)
            .map(|line| MenuButton {
                label: if line == 0 {
                    name.into()
                } else {
                    format!("{name} - Line {}", line + 1)
                },
                tooltip: format!("Write to line {}", line + 1),
                action: format!("{PREFIX}{nonce}/{line}"),
            })
            .collect(),
    });
    Some(BlockUseResult::Success)
}
pub(crate) fn click(player: &Player<'_>, action: &str) {
    let Some((nonce, line)) = action
        .strip_prefix(PREFIX)
        .and_then(|s| s.split_once('/'))
        .and_then(|(nonce, line)| Some((nonce.parse::<u64>().ok()?, line.parse::<i32>().ok()?)))
    else {
        return;
    };
    let session = {
        let mut sessions = SESSIONS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !sessions.get(player.name()).is_some_and(|s| {
            s.nonce == nonce
                && (0..s.lines).contains(&line)
                && s.expires > moddedmc_api::tick_count()
        }) {
            return;
        }
        sessions.remove(player.name()).unwrap()
    };
    player.with_entity_context(|world, entity| {
        if !entity.may_build() || world.dimension_id() != Some(session.dimension.as_str()) {
            return;
        }
        let p = player.position();
        if (p.x - f64::from(session.pos.x) - 0.5).powi(2)
            + (p.y - f64::from(session.pos.y) - 0.5).powi(2)
            + (p.z - f64::from(session.pos.z) - 0.5).powi(2)
            > 64.0
        {
            return;
        }
        let Some(states) = crate::states() else {
            return;
        };
        let Some(before) = world
            .entity_snapshot(session.pos)
            .filter(|s| s.incarnation == session.incarnation)
        else {
            return;
        };
        let Some(link) = states.display_links.get(&before.state) else {
            return;
        };
        if source_id(world, states, shift(session.pos, link.facing ^ 1)) != Some(session.source) {
            return;
        }
        let Ok(mut fields) = fastnbt::from_bytes::<Compound>(&before.nbt) else {
            return;
        };
        let Some(dest) = offset(&fields).and_then(|o| target(session.pos, o)) else {
            return;
        };
        if !target_lines(world, states, dest).is_some_and(|lines| (0..lines).contains(&line)) {
            return;
        }
        fields.insert("TargetLine".into(), Value::Int(line));
        fields.insert(
            "Source".into(),
            Value::Compound(HashMap::from([(
                "Id".into(),
                Value::String(session.source.into()),
            )])),
        );
        if fastnbt::to_bytes(&fields)
            .is_ok_and(|bytes| world.compare_entity(session.pos, &before, &bytes))
        {
            crate::with_world(world, |k| {
                k.display_links.dirty.insert(session.pos);
            });
        }
    });
}
impl Active {
    pub(crate) fn event(&mut self, states: &StateIds, event: &ContentEvent) {
        if event.reason == content::UNLOADED || !states.display_links.contains_key(&event.state) {
            self.links.remove(&event.position);
            self.dirty.remove(&event.position);
        } else {
            self.links.entry(event.position).or_insert(0);
            self.dirty.insert(event.position);
        }
    }
    pub(crate) fn tick(&mut self, world: World<'_>, states: &StateIds, time: u64) {
        let content = match CONTENT.get() {
            Some(c) => *c,
            None => return,
        };
        for (&pos, next) in &mut self.links {
            let dirty = self.dirty.remove(&pos);
            if !dirty && time < *next {
                continue;
            }
            let Some(&link) = states.display_links.get(&read(world, pos)) else {
                continue;
            };
            let now_powered = powered(world, pos, link.facing);
            if now_powered != link.powered
                && let Some(state) = (Link {
                    powered: now_powered,
                    ..link
                })
                .id(content)
            {
                world.write(&[BlockUpdate {
                    position: pos,
                    state,
                    flags: content::UPDATE_ALL,
                }]);
            }
            if now_powered {
                *next = time.saturating_add(REFRESH);
                continue;
            }
            *next = time.saturating_add(REFRESH);
            let Some(before) = world.entity_snapshot(pos) else {
                continue;
            };
            let Ok(fields) = fastnbt::from_bytes::<Compound>(&before.nbt) else {
                continue;
            };
            let Some(dest) = offset(&fields).and_then(|o| target(pos, o)) else {
                continue;
            };
            let Some(Value::Compound(source)) = fields.get("Source") else {
                continue;
            };
            let Some(Value::String(id)) = source.get("Id") else {
                continue;
            };
            let source_pos = shift(pos, link.facing ^ 1);
            if read(world, source_pos) == content::UNLOADED_STATE
                || read(world, dest) == content::UNLOADED_STATE
            {
                continue;
            }
            let Some(text) = source_text(world, states, source_pos, id) else {
                let mut fields = fields;
                fields.remove("Source");
                if let Ok(bytes) = fastnbt::to_bytes(&fields) {
                    world.compare_entity(pos, &before, &bytes);
                }
                continue;
            };
            crate::nixie_tube::display_from_link(world, states, dest, &text);
            let line = match fields.get("TargetLine") {
                Some(Value::Int(line)) => *line,
                _ => 0,
            };
            crate::display_board::display_from_link(world, states, dest, line, &text);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn release_range_and_states() {
        assert_eq!(
            Link::all().map(Link::props).collect::<HashSet<_>>().len(),
            12
        );
        assert!(within([63, 0, 0]));
        assert!(!within([64, 0, 0]));
        assert!(!within([63, 63, 0]));
        assert!(!within([0; 3]));
        assert!(!within([i32::MIN, 0, 0]));
    }
}
