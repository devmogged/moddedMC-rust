//! Released filter panels use the existing sample actions and a live operation limit.
use crate::{MENU_SLOTS, SESSIONS, Session, craft, filter, is_current_block, search, within_reach};
use moddedmc_api::{
    Player,
    content::World,
    inventory_menu::{self, Access, Control, ManagedSlots},
};

pub const STATE: usize = 39;
const DIGITS: u16 = 4;
const ACCESS: [Access; MENU_SLOTS] = [Access {
    take: false,
    insert: false,
}; MENU_SLOTS];

pub fn layout(block: &str) -> Option<&'static str> {
    match block {
        "storagenetwork:filter_kabel" => Some("storagenetwork:link_filter"),
        "storagenetwork:import_filter_kabel" => Some("storagenetwork:import_filter"),
        "storagenetwork:export_kabel" => Some("storagenetwork:export_filter"),
        "storagenetwork:collector" => Some("storagenetwork:collection_filter"),
        _ => None,
    }
}

pub fn numbered(block: &str, policy: &filter::Filter) -> bool {
    matches!(
        block,
        "storagenetwork:import_filter_kabel" | "storagenetwork:export_kabel"
    ) && policy.has_upgrade(filter::Upgrade::Operation)
}

pub fn marker(policy: &filter::Filter) -> Option<Vec<u8>> {
    let operation = policy.has_upgrade(filter::Upgrade::Operation);
    fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "minecraft:paper", "count": 1i32,
        "components": {
            "minecraft:custom_name": format!("Priority {}", policy.priority),
            "minecraft:custom_data": {"moddedmc:screen_state": {
                "priority": policy.priority.to_string(),
                "powered": i32::from(policy.needs_redstone),
                "allow": i32::from(policy.allowlist),
                "operation": i32::from(operation),
                "no_operation": i32::from(!operation),
                "comparison": policy.operation.comparison.label()
            }}
        }
    }))
    .ok()
}

#[allow(clippy::too_many_arguments)]
pub fn open_numbered(
    player: &Player<'_>,
    world: World<'_>,
    id: u64,
    title: &str,
    controls: &[Control],
    tags: &[u8],
    slots: Vec<Option<Vec<u8>>>,
    limit: u32,
) -> bool {
    let (Some((managed, kind)), Ok(catalogue)) = (
        craft::managed(),
        inventory_menu::require_managed_catalogue(),
    ) else {
        return false;
    };
    let samples = controls.iter().fold(0, |mask, c| mask | (1 << c.slot));
    let opened = managed.open(
        player,
        kind,
        id,
        title,
        ManagedSlots {
            world,
            controls,
            context: tags,
            access: &ACCESS,
        },
        || Some(slots),
    ) && catalogue.allow(player, kind, id, samples, 0, false);
    if opened {
        search::attach_number(player, kind, id, DIGITS, &limit.to_string());
    }
    opened
}

pub fn refresh(world: World<'_>, id: u64, session: Session, slots: &[Option<Vec<u8>>]) -> bool {
    let Some((managed, kind)) = craft::managed() else {
        return false;
    };
    if managed.mutate(world, kind, id, &ACCESS, slots, || true)
        && let Ok(mut sessions) = SESSIONS.lock()
        && let Some(current) = sessions.get_mut(&id)
    {
        *current = session;
        return true;
    }
    false
}

/// Called under OPERATIONS. Keep the same menu open, including its cursor and keyboard focus.
pub fn edit(world: World<'_>, player: &Player<'_>, id: u64, session: &Session, text: &str) {
    let (Some(block), Some(api)) = (session.filter_id, crate::RUNTIME.get().copied()) else {
        return;
    };
    if text.len() > usize::from(DIGITS)
        || !text.bytes().all(|b| b.is_ascii_digit())
        || !within_reach(player, &session.dimension, session.site)
        || !is_current_block(api, world, session.site, block)
    {
        return;
    }
    let Ok(limit) = (if text.is_empty() { "0" } else { text }).parse::<u32>() else {
        return;
    };
    let Some((policy, snap)) = filter::load_snapshot(world, session.site, block) else {
        return;
    };
    if !numbered(block, &policy)
        || policy.operation.limit == limit
        || snap.state != session.block_state
        || snap.incarnation != session.incarnation
        || session.filter_snapshot.as_deref() != Some(snap.nbt.as_slice())
    {
        return;
    }
    let mut updated = policy.clone();
    updated.operation.limit = limit;
    let Some(bytes) = filter::transaction_replacement(&snap, block, &policy, &updated) else {
        return;
    };
    if world.compare_entity(session.site, &snap, &bytes) {
        // The host reorders compound keys on read. Record only our own write in
        // that canonical order, never a replacement block or another edit.
        if let Some(saved) = world.entity_snapshot(session.site)
            && saved.state == snap.state
            && saved.incarnation == snap.incarnation
            && let (Ok(before), Ok(after)) = (
                fastnbt::from_bytes::<fastnbt::Value>(&bytes),
                fastnbt::from_bytes::<fastnbt::Value>(&saved.nbt),
            )
            && before == after
            && let Ok(mut sessions) = SESSIONS.lock()
            && let Some(current) = sessions.get_mut(&id)
        {
            current.filter_snapshot = Some(saved.nbt);
        }
        crate::comparator::mark_dimension(world);
    }
}
