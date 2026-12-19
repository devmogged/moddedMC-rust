//! The released Drawer carries the locked item ID, not a stored item or its components.

use fastnbt::Value;
use moddedmc_api::{
    block_output::{self, BreakDecision, CellEdit, PlayerBreak},
    interaction::BlockItemPlaced,
};

use crate::{RUNTIME, blocks, filter, indicator, receiver, stack::Stack};

pub(crate) const ID: &str = "storagenetwork:drawer";
const LOCK: &str = "drawer_locked_item";

fn stamped_drop(item_id: &str) -> Option<Vec<u8>> {
    fastnbt::to_bytes(&fastnbt::nbt!({
        "id": ID, "count": 1i32,
        "components": {"minecraft:custom_data": {"drawer_locked_item": item_id}},
    }))
    .ok()
}

fn carried_imprint(original: &[u8]) -> Option<String> {
    let item = Stack::parse(original).filter(|s| s.id == ID)?;
    let Value::Compound(parts) = item.key.get("components")? else {
        return None;
    };
    let Value::Compound(custom) = parts.get("minecraft:custom_data")? else {
        return None;
    };
    let Value::String(id) = custom.get(LOCK)? else {
        return None;
    };
    (id != "minecraft:air").then(|| id.clone())
}

pub(crate) fn silk_break(event: &PlayerBreak<'_>) -> BreakDecision {
    let Some(api) = RUNTIME.get() else {
        return BreakDecision::Pass;
    };
    if !event.drop_block || !receiver::silk_touch(event.player) {
        return BreakDecision::Pass;
    }
    let Some((policy, snapshot)) = filter::load_snapshot(event.world, event.position, ID)
        .filter(|(_, snapshot)| snapshot.state == event.state)
    else {
        return BreakDecision::Denied;
    };
    let Some(imprint) = policy.patterns.first() else {
        return BreakDecision::Pass;
    };
    let (Some(air), Some(drop)) = (
        api.content.state("minecraft:air"),
        stamped_drop(&imprint.id),
    ) else {
        return BreakDecision::Denied;
    };
    let cell = CellEdit {
        position: event.position,
        state: snapshot.state,
        incarnation: snapshot.incarnation,
        expected: Some(&snapshot.nbt),
        replacement_state: air,
        replacement: None,
    };
    if block_output::require()
        .is_ok_and(|output| output.break_cells(event.world, &[cell], 0, &[&drop], None))
    {
        BreakDecision::Committed
    } else {
        BreakDecision::Denied
    }
}

pub(crate) fn placed(event: &mut BlockItemPlaced<'_>) {
    let Some(api) = RUNTIME.get() else {
        return;
    };
    if !blocks::kind(api.content, event.state).is_some_and(|(def, _)| def.id == ID) {
        return;
    }
    let Some(raw) = carried_imprint(event.original).and_then(|id| indicator(&id)) else {
        return;
    };
    if api.stacks.info(&raw).is_none() {
        return;
    }
    let Some(imprint) = Stack::parse(&raw) else {
        return;
    };
    let Some((current, snapshot)) = filter::load_snapshot(event.world, event.position, ID)
        .filter(|(_, snapshot)| snapshot.state == event.state)
    else {
        return;
    };
    // Only initialize the fresh block. Repeated/stale placement notifications
    // must not overwrite a player's subsequent imprint selection.
    if !current.patterns.is_empty() {
        return;
    }
    let mut next = current.clone();
    next.patterns.push(imprint);
    if !filter::transaction_replacement(&snapshot, ID, &current, &next).is_some_and(|bytes| {
        event
            .world
            .compare_entity(event.position, &snapshot, &bytes)
    }) {
        moddedmc_api::error("storagenetwork: could not restore the Drawer imprint");
    }
}

#[test]
fn silk_touch_drawer_carries_only_the_locked_item_id() {
    let raw = stamped_drop("minecraft:emerald").unwrap();
    let drawer = Stack::parse(&raw).unwrap();
    assert_eq!(drawer.id, ID);
    assert_eq!(drawer.count, 1);
    assert_eq!(carried_imprint(&raw).as_deref(), Some("minecraft:emerald"));
    assert!(carried_imprint(&indicator(ID).unwrap()).is_none());
    assert!(carried_imprint(&stamped_drop("minecraft:air").unwrap()).is_none());
}
