//! Text input uses the existing standalone pack-screen protocol. Sessions
//! are one-use, short lived, and bound to the original player and object.
use crate::{filtering::compound, logistics_package as package, logistics_port as port};
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Menu, MenuButton, Player, Pos,
    content::World,
    entities::ENTITY_SNEAKING,
    interaction::{self, ItemUse, ItemUsePhase, ItemUseResult, PlayerStackData},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex, OnceLock, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

static STACK_DATA: OnceLock<PlayerStackData> = OnceLock::new();
static NONCE: AtomicU64 = AtomicU64::new(1);
static SESSIONS: LazyLock<Mutex<HashMap<String, Session>>> = LazyLock::new(Mutex::default);
const PREFIX: &str = "create:logistics_config/";
const LIMIT: usize = 25;
struct Session {
    nonce: u64,
    expires: u64,
    target: Target,
}
enum Target {
    Filter(Vec<u8>),
    Port {
        dimension: String,
        pos: Pos,
        incarnation: u64,
        address: String,
        accepts: bool,
    },
}
#[derive(Serialize, Deserialize)]
struct FilterState {
    nonce: u64,
    address: String,
}
pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = STACK_DATA.set(interaction::require_player_stack_data()?);
    Ok(())
}
fn nonce() -> u64 {
    NONCE.fetch_add(1, Ordering::Relaxed)
}
fn remember(player: &Player<'_>, nonce: u64, target: Target) {
    let now = moddedmc_api::tick_count();
    let mut sessions = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
    sessions.retain(|_, s| s.expires > now);
    sessions.insert(
        player.name().into(),
        Session {
            nonce,
            expires: now.saturating_add(1200),
            target,
        },
    );
}
pub(crate) fn address_valid(address: &str) -> bool {
    address.encode_utf16().count() <= LIMIT && address.chars().all(|c| !c.is_control() && c != '§')
}
pub(crate) fn filter_address(item: &Value) -> Option<String> {
    let data =
        compound(compound(compound(item)?.get("components")?)?.get("minecraft:custom_data")?)?;
    let Value::ByteArray(raw) = data.get("moddedmc:data")? else {
        return None;
    };
    let bytes: Vec<_> = raw.iter().map(|byte| *byte as u8).collect();
    let state: FilterState = serde_json::from_slice(&bytes).ok()?;
    address_valid(&state.address).then_some(state.address)
}
fn show(player: &Player<'_>, nonce: u64, address: &str, accepts: Option<bool>) {
    let action = |op: &str| format!("{PREFIX}{nonce}/{op}");
    let set = action("set");
    let clear = action("clear");
    let mut actions = HashMap::from([(set.clone(), true), (clear.clone(), false)]);
    let mut rows = vec![
        serde_json::json!({"label":"Save typed address","action":clear,"typed":set,"free_text":true,"close":true}),
        serde_json::json!({"label":"Clear address","action":clear,"close":true}),
    ];
    let mut fallback = vec![MenuButton {
        label: "Clear address".into(),
        tooltip: String::new(),
        action: clear,
    }];
    if let Some(accepts) = accepts {
        let toggle = action("toggle");
        actions.insert(toggle.clone(), false);
        let label = if accepts {
            "Switch to send only"
        } else {
            "Switch to send and receive"
        };
        rows.push(serde_json::json!({"label":label,"action":toggle,"close":true}));
        fallback.push(MenuButton {
            label: label.into(),
            tooltip: String::new(),
            action: toggle,
        });
    }
    let title = if accepts.is_some() {
        "Package Port"
    } else {
        "Package Filter"
    };
    let state = serde_json::json!({"title":title,"current":format!("Address: {}",if address.is_empty(){"(blank)"}else{address}),"rows":rows,"keyboard_rows":true});
    fallback.push(MenuButton {
        label: String::new(),
        action: "moddedmc:pack_screen".into(),
        tooltip:
            serde_json::json!({"id":"create:logistics_config","state":state,"actions":actions,"free_text_actions":[set]})
                .to_string(),
    });
    player.show_menu(&Menu {
        title: title.into(),
        body: format!("Current address: {address}"),
        buttons: fallback,
    });
}
pub(crate) fn filter_use(ctx: &mut ItemUse<'_>) -> ItemUseResult {
    if !ctx.main_hand
        || ctx.phase != ItemUsePhase::Start
        || ctx.player.is_some_and(|p| p.flags() & ENTITY_SNEAKING != 0)
    {
        return ItemUseResult::Pass;
    }
    let Some(player) = ctx.player.and_then(|p| p.as_player()) else {
        return ItemUseResult::Handled;
    };
    if ctx.stack.count() != 1 {
        ctx.action_bar("Hold one Package Filter to edit its address.");
        return ItemUseResult::Handled;
    }
    let Some(item) = ctx
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok())
    else {
        return ItemUseResult::Handled;
    };
    let address = filter_address(&item).unwrap_or_else(|| package::address(&item).to_owned());
    let nonce = nonce();
    let Ok(bytes) = serde_json::to_vec(&FilterState {
        nonce,
        address: address.clone(),
    }) else {
        return ItemUseResult::Handled;
    };
    if ctx.stack.set_data(&bytes) {
        remember(&player, nonce, Target::Filter(bytes));
        show(&player, nonce, &address, None);
    }
    ItemUseResult::Handled
}
pub(crate) fn open_port(player: &Player<'_>, world: World<'_>, pos: Pos) {
    let Some((incarnation, address, accepts)) = port::configuration(world, pos) else {
        return;
    };
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let nonce = nonce();
    remember(
        player,
        nonce,
        Target::Port {
            dimension: dimension.into(),
            pos,
            incarnation,
            address: address.clone(),
            accepts,
        },
    );
    show(player, nonce, &address, Some(accepts));
}
pub(crate) fn click(player: &Player<'_>, action: &str) {
    let Some(action) = action.strip_prefix(PREFIX) else {
        return;
    };
    let mut parts = action.splitn(3, '/');
    let (Some(nonce), Some(op)) = (
        parts.next().and_then(|n| n.parse::<u64>().ok()),
        parts.next(),
    ) else {
        return;
    };
    let text = parts.next();
    let address = match (op, text) {
        ("set", Some(text)) if address_valid(text) => Some(text),
        ("clear", None) => Some(""),
        ("toggle", None) => None,
        _ => return,
    };
    let target = {
        let mut sessions = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(session) = sessions.get(player.name()) else {
            return;
        };
        if session.nonce != nonce || session.expires <= moddedmc_api::tick_count() {
            return;
        }
        let Some(session) = sessions.remove(player.name()) else {
            return;
        };
        session.target
    };
    let changed = match target {
        Target::Filter(expected) => {
            let Some(address) = address else {
                return;
            };
            let Ok(new) = serde_json::to_vec(&FilterState {
                nonce: self::nonce(),
                address: address.into(),
            }) else {
                return;
            };
            STACK_DATA
                .get()
                .is_some_and(|stacks| stacks.replace(player, package::FILTER, &expected, &new))
        }
        Target::Port {
            dimension,
            pos,
            incarnation,
            address: old,
            accepts,
        } => player
            .with_entity_context(|world, entity| {
                if !entity.may_build() || world.dimension_id() != Some(dimension.as_str()) {
                    return false;
                }
                port::configure(
                    player,
                    world,
                    pos,
                    incarnation,
                    (&old, accepts),
                    (
                        address.unwrap_or(&old),
                        if address.is_none() { !accepts } else { accepts },
                    ),
                )
            })
            .unwrap_or(false),
    };
    player.action_bar(if changed {
        "Logistics configuration saved"
    } else {
        "Configuration changed or is no longer accessible"
    });
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn address_limits() {
        assert!(address_valid("Depot-*"));
        assert!(address_valid(""));
        assert!(address_valid("A/B[1-4]?*"));
        assert!(address_valid("倉庫/Depot"));
        assert!(address_valid(&"😀".repeat(12)));
        assert!(!address_valid(&"😀".repeat(13)));
        assert!(!address_valid("§"));
        assert!(!address_valid(&"x".repeat(26)));
        assert!(!address_valid("x\n"));
    }
}
