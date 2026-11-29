//! Item-local regulator editor. Every action checks a unique, rotating stack
//! preimage before writing, so stale views cannot edit replacement items.
use crate::{
    port_policy::{REGULATOR_ITEM, Regulator},
    stack::Stack,
};
use fastnbt::Value;
use moddedmc_api::{
    Player,
    content::World,
    interaction::{PlayerStackData, UseItem, UseResult},
    inventory_menu::{Access, Action, ActionSlots, Actions, Control, MenuKind},
};
use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

const SLOTS: usize = 54;
const TTL: u64 = 6000;
const FIRST_ID: u64 = 0x5254_0000_0000_0001;
const CLEAR: u64 = 100;
const AMOUNT: u64 = 101;
const DELTAS: [i64; 8] = [-1000, -100, -10, -1, 1, 10, 100, 1000];
static NEXT: AtomicU64 = AtomicU64::new(FIRST_ID);
static EDITORS: LazyLock<Mutex<HashMap<u64, Editor>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

struct Editor {
    owner: String,
    dimension: String,
    created: u64,
    expected: Vec<u8>,
    state: Regulator,
    resources: HashMap<u64, Stack>,
}

fn tokenized(state: &Regulator) -> Option<Vec<u8>> {
    let mut fields: HashMap<String, Value> = fastnbt::from_bytes(&state.item_data()?).ok()?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_nanos();
    let counter = NEXT.fetch_add(1, Ordering::Relaxed);
    fields.insert(
        "editor_token".into(),
        Value::String(format!("{stamp:x}-{counter:x}")),
    );
    let bytes = fastnbt::to_bytes(&fields).ok()?;
    (bytes.len() <= moddedmc_api::interaction::MAX_STACK_DATA).then_some(bytes)
}

fn icon(id: &str, count: u32) -> Option<Vec<u8>> {
    fastnbt::to_bytes(&HashMap::from([
        ("id", Value::String(id.into())),
        ("count", Value::Int(count as i32)),
    ]))
    .ok()
}

fn show(
    player: &Player<'_>,
    world: World<'_>,
    menus: Actions,
    kind: MenuKind,
    state: Regulator,
    expected: Vec<u8>,
) -> bool {
    let Some(dimension) = world.dimension_id() else {
        return false;
    };
    let mut slots = vec![None; SLOTS];
    let mut controls = Vec::new();
    let Some(resources) = player.with_entity_context(|_, entity| {
        (0..36u32)
            .chain(std::iter::once(40))
            .filter_map(|slot| {
                let resource = Stack::parse(&entity.player_inventory_stack(slot)?)?;
                if resource.id == REGULATOR_ITEM
                    || Regulator::new(&resource, state.desired).is_none()
                {
                    return None;
                }
                Some((u64::from(slot), resource))
            })
            .collect::<HashMap<_, _>>()
    }) else {
        return false;
    };
    for (&slot, resource) in &resources {
        slots[slot as usize] = resource.with_count(1);
        controls.push(Control {
            slot: slot as u8,
            tag: slot,
        });
    }
    slots[41] = state
        .resource
        .as_ref()
        .and_then(|resource| resource.with_count(1));
    slots[42] = icon("minecraft:barrier", 1);
    controls.push(Control {
        slot: 42,
        tag: CLEAR,
    });
    for (index, delta) in DELTAS.iter().enumerate() {
        let id = match delta.unsigned_abs() {
            1 => "minecraft:iron_nugget",
            10 => "minecraft:iron_ingot",
            100 => "minecraft:gold_ingot",
            _ => "minecraft:diamond",
        };
        slots[45 + index] = icon(id, 1);
        controls.push(Control {
            slot: (45 + index) as u8,
            tag: AMOUNT + index as u64,
        });
    }
    let title = format!(
        "Regulator: {} | -1000 -100 -10 -1 +1 +10 +100 +1000",
        state.desired
    );
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let now = moddedmc_api::tick_count();
    let Ok(mut sessions) = EDITORS.lock() else {
        return false;
    };
    sessions.retain(|_, editor| {
        editor.owner != player.name() && now.saturating_sub(editor.created) <= TTL
    });
    sessions.insert(
        id,
        Editor {
            owner: player.name().into(),
            dimension: dimension.into(),
            created: now,
            expected,
            state,
            resources,
        },
    );
    drop(sessions);
    let opened = menus.open(
        player,
        kind,
        id,
        &title,
        ActionSlots {
            world,
            access: &[Access {
                take: false,
                insert: false,
            }; SLOTS],
            controls: &controls,
        },
        || Some(slots),
    );
    if !opened {
        if let Ok(mut sessions) = EDITORS.lock() {
            sessions.remove(&id);
        }
    }
    opened
}

pub fn use_item(ctx: &mut UseItem<'_>, menus: Actions, kind: MenuKind) -> UseResult {
    if ctx.stack.count() != 1 {
        return UseResult::Fail;
    }
    let Some(player) = ctx.player.and_then(|entity| entity.as_player()) else {
        return UseResult::Fail;
    };
    if ctx.sneaking() {
        if ctx.stack.set_data(&[]) {
            player.action_bar("Regulator configuration cleared");
            return UseResult::Success;
        }
        return UseResult::Fail;
    }
    let state = match ctx.stack.data() {
        Some(data) if !data.is_empty() => match Regulator::from_item_data(&data) {
            Some(state) => state,
            None => return UseResult::Fail,
        },
        _ => Regulator::blank(),
    };
    let Some(expected) = tokenized(&state) else {
        return UseResult::Fail;
    };
    if !ctx.stack.set_data(&expected) {
        return UseResult::Fail;
    }
    if show(&player, ctx.world, menus, kind, state, expected) {
        UseResult::Consume
    } else {
        UseResult::Fail
    }
}

pub fn action(ctx: &Action<'_>, menus: Actions, kind: MenuKind, stacks: PlayerStackData) -> bool {
    if !owns(ctx.inventory) {
        return false;
    }
    let Some(mut editor) = EDITORS
        .lock()
        .ok()
        .and_then(|mut sessions| sessions.remove(&ctx.inventory))
    else {
        return true;
    };
    if editor.owner != ctx.player.name()
        || ctx.world.dimension_id() != Some(editor.dimension.as_str())
        || moddedmc_api::tick_count().saturating_sub(editor.created) > TTL
        || !stacks.contains(&ctx.player, REGULATOR_ITEM, &editor.expected)
    {
        return true;
    }
    if let Some(resource) = editor.resources.get(&ctx.tag) {
        let Some(state) = Regulator::new(resource, editor.state.desired) else {
            return true;
        };
        editor.state = state;
    } else if ctx.tag == CLEAR {
        editor.state.resource = None;
    } else if let Some(index) = ctx
        .tag
        .checked_sub(AMOUNT)
        .and_then(|index| usize::try_from(index).ok())
    {
        let Some(delta) = DELTAS.get(index) else {
            return true;
        };
        editor.state.desired = editor
            .state
            .desired
            .saturating_add_signed(*delta)
            .min(i64::MAX as u64);
    } else {
        return true;
    }
    let Some(next) = tokenized(&editor.state) else {
        return true;
    };
    if stacks.replace(&ctx.player, REGULATOR_ITEM, &editor.expected, &next) {
        let _ = show(&ctx.player, ctx.world, menus, kind, editor.state, next);
    }
    true
}

pub fn owns(inventory: u64) -> bool {
    inventory >> 48 == FIRST_ID >> 48
}

pub fn invalidate(owner: &str) {
    if let Ok(mut sessions) = EDITORS.lock() {
        sessions.retain(|_, editor| editor.owner != owner);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn editor_tokens_rotate_without_changing_resource_or_amount() {
        let state = Regulator::new(
            &Stack::parse(&icon("minecraft:diamond", 12).unwrap()).unwrap(),
            12345,
        )
        .unwrap();
        let first = tokenized(&state).unwrap();
        let second = tokenized(&state).unwrap();
        assert_ne!(first, second);
        for bytes in [first, second] {
            let decoded = Regulator::from_item_data(&bytes).unwrap();
            assert_eq!(decoded.desired, 12345);
            assert!(
                decoded
                    .resource
                    .unwrap()
                    .same_item(state.resource.as_ref().unwrap())
            );
        }
        assert!(owns(FIRST_ID));
        assert!(!owns(0x5253_0000_0000_0001));
    }
}
