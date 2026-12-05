//! Held controller ghost samples. The real cursor and player items are never consumed.
use super::{Configuration, ID, NONCE, configuration};
use crate::{belt_inventory::with_count, processing_recipes::item_id};
use fastnbt::{ByteArray, Value};
use moddedmc_api::{
    InterfaceUnavailable, Player, RegistrationError, Registry,
    content::World,
    entities::Entity,
    inventory_menu::{
        self, Access, Action, ActionSlots, Actions, Change, Control, Cursor, MenuKind,
    },
    player_transactions::{self, SlotEdit},
};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock, PoisonError, atomic::Ordering},
};

const ACCESS: [Access; 18] = [Access {
    take: false,
    insert: false,
}; 18];
static CURSOR: OnceLock<Cursor> = OnceLock::new();
static MENUS: OnceLock<Actions> = OnceLock::new();
static KIND: OnceLock<MenuKind> = OnceLock::new();
static REQUESTS: LazyLock<Mutex<HashMap<(usize, i32), Request>>> = LazyLock::new(Mutex::default);
static SESSIONS: LazyLock<Mutex<HashMap<u64, Session>>> = LazyLock::new(Mutex::default);

struct Request {
    slot: u32,
    item: Value,
}

#[derive(Clone)]
struct Session {
    world: usize,
    player: i32,
    owner: String,
    slot: u32,
    expected: Vec<u8>,
    expires: u64,
}

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = CURSOR.set(inventory_menu::require_cursor()?);
    let _ = MENUS.set(inventory_menu::require_actions()?);
    player_transactions::require().map(|_| ())
}

pub(super) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let menus = MENUS.get().ok_or(RegistrationError::InvalidDefinition)?;
    let _ = KIND.set(menus.menus().register(registry, changed)?);
    menus.on_action(registry, action)
}

// Ghost slots have no real backing inventory and reject any container mutation.
fn changed(_change: Change<'_>) {}

pub(super) fn request(world: World<'_>, player: Entity<'_>, raw: Option<Vec<u8>>) {
    let Some(slot) = player.player_selected_slot().filter(|&slot| slot < 9) else {
        return;
    };
    let Some(item) = raw
        .and_then(|raw| fastnbt::from_bytes::<Value>(&raw).ok())
        .filter(|v| item_id(v) == Some(ID))
    else {
        return;
    };
    REQUESTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert((world.id(), player.id()), Request { slot, item });
}

fn encode(mut item: Value, config: &Configuration) -> Option<Vec<u8>> {
    let Value::Compound(root) = &mut item else {
        return None;
    };
    let Value::Compound(components) = root
        .entry("components".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    let Value::Compound(data) = components
        .entry("minecraft:custom_data".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    data.insert(
        "moddedmc:data".into(),
        Value::ByteArray(ByteArray::new(
            fastnbt::to_bytes(config)
                .ok()?
                .into_iter()
                .map(|b| b as i8)
                .collect(),
        )),
    );
    fastnbt::to_bytes(&item).ok()
}

fn menu_slot(index: usize) -> usize {
    index / 2 + (index % 2) * 9
}

fn stacks(config: &Configuration) -> Option<Vec<Option<Vec<u8>>>> {
    let mut slots = vec![None; ACCESS.len()];
    for (index, sample) in config.samples.iter().enumerate() {
        if item_id(sample).is_some() {
            slots[menu_slot(index)] = Some(fastnbt::to_bytes(sample).ok()?);
        }
    }
    Some(slots)
}

fn matching(entity: Entity<'_>, session: &Session) -> bool {
    entity.may_build()
        && super::can_control(entity)
        && entity.player_selected_slot() == Some(session.slot)
        && entity.player_inventory_stack(session.slot).as_ref() == Some(&session.expected)
}

fn open(world: World<'_>, entity: Entity<'_>, req: Request) -> Option<()> {
    if !entity.may_build()
        || !super::can_control(entity)
        || entity.player_selected_slot() != Some(req.slot)
    {
        return None;
    }
    let player = entity.as_player()?;
    let before = entity.player_inventory_stack(req.slot)?;
    let item: Value = fastnbt::from_bytes(&before).ok()?;
    if item != req.item {
        return None;
    }
    let mut config = configuration(&item);
    config.nonce = NONCE.fetch_add(1, Ordering::Relaxed);
    let replacement = encode(item, &config)?;
    if !player_transactions::require().ok()?.compare(
        world,
        entity,
        &[SlotEdit {
            slot: req.slot,
            expected: &before,
            replacement: &replacement,
        }],
        None,
    ) {
        return None;
    }
    let expected = entity.player_inventory_stack(req.slot)?;
    show(
        world,
        &player,
        Session {
            world: world.id(),
            player: entity.id(),
            owner: player.name().into(),
            slot: req.slot,
            expected,
            expires: moddedmc_api::tick_count().saturating_add(1200),
        },
        &config,
    )
}

fn show(
    world: World<'_>,
    player: &Player<'_>,
    session: Session,
    config: &Configuration,
) -> Option<()> {
    // A new view gets fresh display stacks. The native menu carries the real
    // cursor across reopen, so no item is spent or returned by a ghost edit.
    let id = NONCE.fetch_add(1, Ordering::Relaxed);
    let controls: Vec<_> = (0..12)
        .map(|i| Control {
            slot: menu_slot(i) as u8,
            tag: i as u64,
        })
        .collect();
    let slots = stacks(config)?;
    let mask = controls.iter().fold(0, |mask, c| mask | 1u64 << c.slot);
    let (menus, kind) = (*MENUS.get()?, *KIND.get()?);
    {
        let mut sessions = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
        sessions.retain(|_, s| s.owner != player.name());
        sessions.insert(id, session);
    }
    if !menus.open(
        player,
        kind,
        id,
        "Linked Controller - Forward / Back / Left / Right / Jump / Sneak",
        ActionSlots {
            world,
            access: &ACCESS,
            controls: &controls,
        },
        || Some(slots),
    ) || !CURSOR.get()?.accept(player, kind, id, mask)
    {
        SESSIONS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id);
        return None;
    }
    Some(())
}

pub(crate) fn tick(world: World<'_>) {
    // Opening a stock inventory from a held-stack callback can reenter that
    // inventory. Defer until the world tick, after its transaction commits.
    let requests = {
        let mut pending = REQUESTS.lock().unwrap_or_else(PoisonError::into_inner);
        let keys: Vec<_> = pending
            .keys()
            .filter(|k| k.0 == world.id())
            .copied()
            .collect();
        keys.into_iter()
            .filter_map(|key| pending.remove(&key).map(|r| (key.1, r)))
            .collect::<Vec<_>>()
    };
    let Some(entities) = crate::ENTITIES.get() else {
        return;
    };
    for (id, req) in requests {
        entities.with_entity(world, id, |entity| open(world, entity, req));
    }
    let sessions: Vec<_> = SESSIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .filter(|(_, s)| s.world == world.id())
        .map(|(&id, s)| (id, s.clone()))
        .collect();
    for (id, session) in sessions {
        if session.expires <= moddedmc_api::tick_count()
            || !entities
                .with_entity(world, session.player, |entity| matching(entity, &session))
                .unwrap_or(false)
        {
            SESSIONS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&id);
        }
    }
}

fn edit(
    world: World<'_>,
    entity: Entity<'_>,
    player: &Player<'_>,
    id: u64,
    mut session: Session,
    index: usize,
) -> Option<()> {
    if !matching(entity, &session) {
        return None;
    }
    let kind = *KIND.get()?;
    let cursor = CURSOR.get()?.get(player, kind, id)?;
    let sample = if cursor.is_empty() {
        Value::Compound(HashMap::new())
    } else {
        let item: Value = fastnbt::from_bytes(&cursor).ok()?;
        item_id(&item)?;
        with_count(&item, 1)
    };
    let item: Value = fastnbt::from_bytes(&session.expected).ok()?;
    let mut config = configuration(&item);
    config.samples[index] = sample;
    let replacement = encode(item, &config)?;
    if !player_transactions::require().ok()?.compare(
        world,
        entity,
        &[SlotEdit {
            slot: session.slot,
            expected: &session.expected,
            replacement: &replacement,
        }],
        None,
    ) {
        return None;
    }
    session.expected = entity.player_inventory_stack(session.slot)?;
    show(world, player, session, &config)
}

fn action(ctx: Action<'_>) {
    if ctx.tag >= 12 {
        return;
    }
    let session = {
        let mut sessions = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
        if !sessions.get(&ctx.inventory).is_some_and(|s| {
            s.owner == ctx.player.name()
                && s.world == ctx.world.id()
                && s.expires > moddedmc_api::tick_count()
        }) {
            return;
        }
        sessions.remove(&ctx.inventory).unwrap()
    };
    ctx.player.with_entity_context(|world, entity| {
        edit(
            world,
            entity,
            &ctx.player,
            ctx.inventory,
            session,
            ctx.tag as usize,
        )
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ghost_slots_keep_pair_order_and_components() {
        let item = Value::Compound(HashMap::from([
            ("id".into(), Value::String(ID.into())),
            ("count".into(), Value::Int(1)),
        ]));
        let mut config = configuration(&item);
        let sample = Value::Compound(HashMap::from([
            ("id".into(), Value::String("minecraft:diamond".into())),
            ("count".into(), Value::Int(1)),
            (
                "components".into(),
                Value::Compound(HashMap::from([(
                    "minecraft:custom_data".into(),
                    Value::Compound(HashMap::from([("Marker".into(), Value::Int(7))])),
                )])),
            ),
        ]));
        config.samples[11] = sample.clone();
        let encoded = encode(item, &config).unwrap();
        let decoded = configuration(&fastnbt::from_bytes(&encoded).unwrap());
        assert_eq!(decoded.samples[11], sample);
        let slots = stacks(&decoded).unwrap();
        assert_eq!(
            fastnbt::from_bytes::<Value>(slots[14].as_ref().unwrap()).unwrap(),
            sample
        );
        assert_eq!(slots.iter().flatten().count(), 1);
    }
}
