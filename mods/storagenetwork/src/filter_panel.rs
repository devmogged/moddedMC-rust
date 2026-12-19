//! Released filter panels use the existing sample actions and a live operation limit.
use crate::{
    MENU_SLOTS, Runtime, SESSIONS, Session, chunkload, craft, filter, is_current_block,
    release_layouts::{CABLE_UPGRADE_LIMIT, CABLE_UPGRADE_SLOTS},
    search,
    stack::Stack,
    within_reach,
};
use moddedmc_api::{
    Player,
    containers::CatalogueView,
    content::World,
    inventory_menu::{self, Access, Control, GhostClick, GhostClickKind, ManagedSlots},
    multi_entity_cas::Participant,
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

pub fn has_rack(block: &str) -> bool {
    matches!(
        block,
        "storagenetwork:import_filter_kabel"
            | "storagenetwork:export_kabel"
            | "storagenetwork:import_kabel"
            | "storagenetwork:process_kabel"
    )
}

pub fn supports_number(block: &str) -> bool {
    matches!(
        block,
        "storagenetwork:import_filter_kabel" | "storagenetwork:export_kabel"
    )
}

pub fn managed(block: &str, policy: &filter::Filter) -> bool {
    supports_number(block) && policy.operation.limit <= 9999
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
pub fn open(
    player: &Player<'_>,
    world: World<'_>,
    id: u64,
    title: &str,
    controls: &[Control],
    tags: &[u8],
    slots: Vec<Option<Vec<u8>>>,
    limit: Option<u32>,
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
    ) && catalogue.allow(player, kind, id, samples, 0, true);
    if opened && let Some(limit) = limit {
        search::attach_number(player, kind, id, DIGITS, &limit.to_string());
    }
    opened
}

pub fn refresh(
    player: &Player<'_>,
    world: World<'_>,
    id: u64,
    session: Session,
    slots: &[Option<Vec<u8>>],
    limit: Option<u32>,
) -> bool {
    let Some((managed, kind)) = craft::managed() else {
        return false;
    };
    if managed.mutate(world, kind, id, &ACCESS, slots, || true)
        && let Ok(mut sessions) = SESSIONS.lock()
        && let Some(current) = sessions.get_mut(&id)
    {
        *current = session;
        drop(sessions);
        if let Some(limit) = limit {
            search::attach_number(player, kind, id, DIGITS, &limit.to_string());
        }
        return true;
    }
    false
}

pub fn install_held(
    api: Runtime,
    ctx: &crate::UseBlock<'_>,
    block: &str,
    item: &Stack,
    upgrade: filter::Upgrade,
) -> bool {
    let Some((before, snapshot)) = filter::load_snapshot(ctx.world, ctx.position, block) else {
        return false;
    };
    let mut after = before.clone();
    if snapshot.state != ctx.state || !after.install(None, item) {
        return false;
    }
    let Some(bytes) = filter::transaction_replacement(&snapshot, block, &before, &after) else {
        return false;
    };
    let committed = if ctx.creative {
        ctx.world.compare_entity(ctx.position, &snapshot, &bytes)
    } else {
        let remaining = match item.count {
            1 => Vec::new(),
            count => {
                let Some(bytes) = item.with_count(count - 1) else {
                    return false;
                };
                bytes
            }
        };
        ctx.compare_hand_block(&item.raw, &remaining, &snapshot, &bytes)
    };
    if committed {
        if upgrade == filter::Upgrade::Chunkload {
            chunkload::refresh(api, ctx.world, ctx.position);
        }
        crate::reconsider_cable_rate(ctx.world, ctx.position, block, &before, &after);
    }
    committed
}

/// Commit the exact cursor or player slot and cable image in one transaction.
/// A player shift-click searches the rack in reverse, like moveItemStackTo.
pub fn transfer(
    api: Runtime,
    session: &Session,
    block: &str,
    click: &GhostClick<'_>,
    target: Option<usize>,
) -> bool {
    if !has_rack(block) {
        return false;
    }
    let world = click.world;
    let Some((before, snapshot)) = filter::load_snapshot(world, session.site, block) else {
        return false;
    };
    if snapshot.incarnation != session.incarnation
        || snapshot.state != session.block_state
        || session.filter_snapshot.as_deref() != Some(&snapshot.nbt)
    {
        return false;
    }
    let kind = if managed(block, &before) {
        let Some((_, kind)) = craft::managed() else {
            return false;
        };
        kind
    } else {
        api.kind
    };
    let view = CatalogueView {
        player: &click.player,
        menu: (kind, click.inventory),
        cursor: click.cursor.unwrap_or_default(),
    };
    let quick = click.kind == GhostClickKind::QuickMove;
    let Some(slot) = target.or_else(|| {
        (0..CABLE_UPGRADE_SLOTS)
            .rev()
            .find(|&i| before.upgrade(i).is_none())
    }) else {
        return false;
    };
    let mut after = before.clone();
    let mut source = None;
    let existing = before.upgrade(slot);
    if let Some(item) = existing {
        if (!quick && click.cursor.is_some())
            || !click
                .stack
                .and_then(Stack::parse)
                .is_some_and(|s| s.count == item.count && s.same_item(item))
            || !after.remove_upgrade(slot)
        {
            return false;
        }
    } else {
        let raw = if let Some(index) = click.player_slot {
            let (Ok(index), Some(raw)) = (u8::try_from(index), click.stack) else {
                return false;
            };
            source = Some((index, raw));
            raw
        } else if !quick && let Some(raw) = click.cursor {
            raw
        } else {
            return false;
        };
        if !Stack::parse(raw).is_some_and(|item| after.install(Some(slot), &item)) {
            return false;
        }
    }
    let Some(bytes) = filter::transaction_replacement(&snapshot, block, &before, &after) else {
        return false;
    };
    let cell = Participant {
        position: session.site,
        expected: &snapshot,
        replacement: &bytes,
    };
    let committed = if let Some(item) = existing {
        api.linked
            .content
            .withdraw(world, view, cell, &item.raw, quick)
    } else {
        api.linked
            .content
            .deposit(world, view, cell, CABLE_UPGRADE_LIMIT, source)
    };
    if committed {
        if before.has_upgrade(filter::Upgrade::Chunkload)
            != after.has_upgrade(filter::Upgrade::Chunkload)
        {
            chunkload::refresh(api, world, session.site);
        }
        crate::reconsider_cable_rate(world, session.site, block, &before, &after);
    }
    committed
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
    if !managed(block, &policy)
        || !policy.has_upgrade(filter::Upgrade::Operation)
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
