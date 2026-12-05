//! Stock-client projection of the released Experience Hatch value settings board.
//! A short item click sets a ghost fluid sample; empty-hand plate click opens
//! the vanilla dialog because stock clients do not send Create's hold packet.
use fastnbt::Value;
use moddedmc_api::{
    Menu, MenuButton, Player, Pos,
    content::EntitySnapshot,
    interaction::{BlockUseResult, UseBlock},
};
use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};
type Tag = HashMap<String, Value>;
const PREFIX: &str = "create_enchantment_industry:hatch_settings/";
const SAMPLE: &str = "minecraft:experience_bottle";
const MAX_SCROLL: u32 = 100;

pub(super) fn filter_hit(facing: usize, hit: [f32; 3]) -> bool {
    let [x, z] = [[0., -1.], [0., 1.], [-1., 0.], [1., 0.]][facing];
    let center = [0.5 + x * 1.5 / 16., 5.15 / 16. - 0.125, 0.5 + z * 1.5 / 16.];
    hit.into_iter()
        .zip(center)
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f32>()
        < (0.5_f32 * 0.965 / 2.).powi(2)
}

fn is_sample(data: &Tag) -> bool {
    matches!(data.get("id"), Some(Value::String(id)) if id == SAMPLE)
}

pub(super) fn ordinary_filter(data: &Tag) -> bool {
    match data.get("Filter") {
        None => true,
        Some(Value::Compound(filter)) => filter.is_empty() || is_sample(filter),
        _ => false,
    }
}

fn scroll(data: &Tag) -> Option<u32> {
    match data.get("Scroll") {
        None => Some(0),
        Some(Value::Int(v)) => u32::try_from(*v).ok().filter(|v| *v <= MAX_SCROLL),
        _ => None,
    }
}

struct Session {
    nonce: u64,
    dimension: String,
    pos: Pos,
    state: u32,
    incarnation: u64,
    old_scroll: u32,
    old_filter: Option<Value>,
    range: Option<u32>,
    expires: u64,
}
static SESSIONS: LazyLock<Mutex<HashMap<String, Session>>> = LazyLock::new(Mutex::default);
static NONCE: AtomicU64 = AtomicU64::new(1);

fn label(value: u32) -> String {
    if value == 0 {
        "All XP".into()
    } else {
        format!("{} XP", value * 10)
    }
}

fn show(player: &Player<'_>, mut session: Session) {
    session.nonce = NONCE.fetch_add(1, Ordering::Relaxed);
    let nonce = session.nonce;
    let button = |label: String, op: &str, value: u32| MenuButton {
        label,
        tooltip: String::new(),
        action: format!("{PREFIX}{nonce}/{op}/{value}"),
    };
    let buttons = match session.range {
        None => {
            let mut buttons = vec![button(label(0), "value", 0)];
            buttons.extend(
                (0..10)
                    .map(|r| button(format!("{}-{} XP", r * 100 + 10, (r + 1) * 100), "range", r)),
            );
            buttons.push(button("Clear fluid filter".into(), "clear", 0));
            buttons
        }
        Some(r) => (r * 10 + 1..=r * 10 + 10)
            .map(|v| button(label(v), "value", v))
            .collect(),
    };
    let body = format!(
        "Current exchange: {}. Choose the maximum per use.",
        label(session.old_scroll)
    );
    {
        let mut sessions = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
        sessions.retain(|_, s| s.expires > moddedmc_api::tick_count());
        sessions.insert(player.name().into(), session);
    }
    player.show_menu(&Menu {
        title: "Experience Exchange".into(),
        body,
        buttons,
    });
}

fn update(
    world: moddedmc_api::content::World<'_>,
    pos: Pos,
    old: &EntitySnapshot,
    data: &Tag,
) -> bool {
    fastnbt::to_bytes(data).is_ok_and(|bytes| world.compare_entity(pos, old, &bytes))
}

pub(super) fn interact(ctx: &mut UseBlock<'_>, facing: usize) -> Option<BlockUseResult> {
    if !ctx.main_hand || ctx.sneaking || !filter_hit(facing, ctx.hit) {
        return None;
    }
    let player = ctx.player.filter(|p| p.may_build())?.as_player()?;
    let old = ctx.world.entity_snapshot(ctx.position)?;
    let mut data: Tag = fastnbt::from_bytes(&old.nbt).ok()?;
    if ctx.stack.count() != 0 {
        let mut held: Tag = fastnbt::from_bytes(&ctx.stack.read()?).ok()?;
        if matches!(held.get("id"), Some(Value::String(id)) if id == "create:wrench" || id == "create:clipboard")
        {
            return None;
        }
        if !is_sample(&held) {
            player.action_bar("Invalid experience fluid filter");
            return Some(BlockUseResult::Fail);
        }
        held.insert("count".into(), Value::Int(1));
        data.insert("Filter".into(), Value::Compound(held));
        return Some(if update(ctx.world, ctx.position, &old, &data) {
            player.action_bar("Experience fluid filter set");
            BlockUseResult::Success
        } else {
            BlockUseResult::Fail
        });
    }
    show(
        &player,
        Session {
            nonce: 0,
            dimension: ctx.world.dimension_id()?.into(),
            pos: ctx.position,
            state: old.state,
            incarnation: old.incarnation,
            old_scroll: scroll(&data)?,
            old_filter: data.get("Filter").cloned(),
            range: None,
            expires: moddedmc_api::tick_count().saturating_add(1200),
        },
    );
    Some(BlockUseResult::Success)
}

pub(super) fn click(player: &Player<'_>, action: &str) {
    let Some((nonce, op, value)) = action.strip_prefix(PREFIX).and_then(|s| {
        let (n, s) = s.split_once('/')?;
        let (op, v) = s.split_once('/')?;
        Some((n.parse::<u64>().ok()?, op, v.parse::<u32>().ok()?))
    }) else {
        return;
    };
    let mut session = {
        let mut sessions = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
        if !sessions.get(player.name()).is_some_and(|s| {
            s.nonce == nonce
                && s.expires > moddedmc_api::tick_count()
                && match (op, s.range) {
                    ("range", None) => value < 10,
                    ("clear" | "value", None) => value == 0,
                    ("value", Some(r)) => (r * 10 + 1..=r * 10 + 10).contains(&value),
                    _ => false,
                }
        }) {
            return;
        }
        sessions.remove(player.name()).unwrap()
    };
    let valid = player
        .with_entity_context(|world, entity| {
            if !entity.may_build() || world.dimension_id() != Some(session.dimension.as_str()) {
                return false;
            }
            let p = player.position();
            if (p.x - f64::from(session.pos.x) - 0.5).powi(2)
                + (p.y - f64::from(session.pos.y) - 0.5).powi(2)
                + (p.z - f64::from(session.pos.z) - 0.5).powi(2)
                > 64.
            {
                return false;
            }
            let Some(old) = world.entity_snapshot(session.pos).filter(|s| {
                s.state == session.state
                    && s.incarnation == session.incarnation
                    && crate::experience_hatch::is_state(s.state)
            }) else {
                return false;
            };
            let Ok(mut data) = fastnbt::from_bytes::<Tag>(&old.nbt) else {
                return false;
            };
            if scroll(&data) != Some(session.old_scroll)
                || data.get("Filter") != session.old_filter.as_ref()
            {
                return false;
            }
            match op {
                "range" => true,
                "clear" => {
                    data.remove("Filter");
                    update(world, session.pos, &old, &data)
                }
                "value" => {
                    data.insert("Scroll".into(), Value::Int(value as i32));
                    update(world, session.pos, &old, &data)
                }
                _ => false,
            }
        })
        .unwrap_or(false);
    if valid && op == "range" {
        session.range = Some(value);
        show(player, session);
    } else if valid {
        player.action_bar(
            if op == "clear" {
                "Experience fluid filter cleared".into()
            } else {
                format!("Exchange: {}", label(value))
            }
            .as_str(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plate_geometry_and_default_filter() {
        for f in 0..4 {
            let [x, z] = [[0., -1.], [0., 1.], [-1., 0.], [1., 0.]][f];
            assert!(filter_hit(
                f,
                [0.5 + x * 1.5 / 16., 5.15 / 16. - 0.125, 0.5 + z * 1.5 / 16.]
            ));
            assert!(!filter_hit(f, [0.5, 0.8, 0.5]));
        }
        let mut data = Tag::new();
        assert!(ordinary_filter(&data));
        data.insert("Filter".into(), fastnbt::nbt!({"id":SAMPLE,"count":1}));
        assert!(ordinary_filter(&data));
        data.insert(
            "Filter".into(),
            fastnbt::nbt!({"id":"minecraft:water_bucket","count":1}),
        );
        assert!(!ordinary_filter(&data));
    }
}
