//! A Smithing Press owns two one-slot inventories. Release both in the same
//! decision as removal, rather than depending on the next machine tick.
use super::{CONTENT, ID, Slot, Tag, Value, is_state, load, one, slot};
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    block_output::{self, BreakDecision, CellEdit},
    content::World,
};

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let output = block_output::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    output.on_player_break(reg, |event| {
        if !event.allowed {
            return BreakDecision::Pass;
        }
        break_loaded(event.world, event.position, event.state, || {
            // The released loot table has a single self drop. A wrong tool
            // or creative break suppresses that drop, not the stored items.
            if event.drop_block {
                let block = one(Tag::from([("id".into(), Value::String(ID.into()))]));
                Some(vec![canonical_stack(block)?])
            } else {
                Some(Vec::new())
            }
        })
    })?;
    output.on_non_player_break(reg, |event| {
        if !event.drop_items {
            return BreakDecision::Pass;
        }
        break_loaded(event.world, event.position, event.state, || {
            event.drops_at(event.position, event.state)
        })
    })
}

// The journal compares the decoded stack's exact save image. Even a plain
// block drop needs its empty component patch; never discard an existing one.
fn canonical_stack(mut stack: Tag) -> Option<Vec<u8>> {
    stack
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Tag::new()));
    fastnbt::to_bytes(&stack).ok()
}

pub(super) fn contents(data: &Tag) -> Option<Vec<Vec<u8>>> {
    let mut items = Vec::new();
    for which in [Slot::Template, Slot::Addition] {
        if let Some(stack) = slot(data, which)? {
            items.push(canonical_stack(stack)?);
        }
    }
    Some(items)
}

fn break_loaded(
    world: World<'_>,
    position: Pos,
    state: u32,
    block_loot: impl FnOnce() -> Option<Vec<Vec<u8>>>,
) -> BreakDecision {
    if !is_state(state) {
        return BreakDecision::Pass;
    }
    let Some((snapshot, data)) = load(world, position).filter(|(old, _)| old.state == state) else {
        return BreakDecision::Denied;
    };
    let Some(mut drops) = contents(&data) else {
        return BreakDecision::Denied;
    };
    if drops.is_empty() {
        return BreakDecision::Pass;
    }
    let Some(air) = CONTENT.get().and_then(|c| c.state("minecraft:air")) else {
        return BreakDecision::Denied;
    };
    let Some(loot) = block_loot() else {
        return BreakDecision::Denied;
    };
    drops.extend(loot);
    let cell = CellEdit {
        position,
        state,
        incarnation: snapshot.incarnation,
        expected: Some(&snapshot.nbt),
        replacement_state: air,
        replacement: None,
    };
    let stacks: Vec<_> = drops.iter().map(Vec::as_slice).collect();
    if block_output::require().is_ok_and(|out| out.break_cells(world, &[cell], 0, &stacks, None)) {
        BreakDecision::Committed
    } else {
        BreakDecision::Denied
    }
}

#[cfg(test)]
mod tests {
    use super::super::set_slot;
    use super::*;

    fn marked(id: &str, n: i32) -> Tag {
        Tag::from([
            ("id".into(), Value::String(id.into())),
            ("count".into(), Value::Int(n)),
            (
                "components".into(),
                Value::Compound(Tag::from([(
                    "minecraft:custom_data".into(),
                    Value::Compound(Tag::from([("Marker".into(), Value::Int(n))])),
                )])),
            ),
        ])
    }

    #[test]
    fn releases_whole_marked_stacks_without_slot_or_machine_fields() {
        let mut data = Tag::from([("Ticks".into(), Value::Int(40))]);
        assert!(contents(&data).unwrap().is_empty());
        let template = marked("minecraft:netherite_upgrade_smithing_template", 2);
        let addition = marked("minecraft:netherite_ingot", 3);
        set_slot(&mut data, Slot::Template, Some(template.clone()));
        set_slot(&mut data, Slot::Addition, Some(addition.clone()));
        let items: Vec<Tag> = contents(&data)
            .unwrap()
            .iter()
            .map(|raw| fastnbt::from_bytes(raw).unwrap())
            .collect();
        assert_eq!(items, [template, addition]);
    }

    #[test]
    fn plain_stacks_include_the_empty_component_patch() {
        let mut data = Tag::new();
        let item = one(Tag::from([("id".into(), Value::String(ID.into()))]));
        set_slot(&mut data, Slot::Template, Some(item));
        let raw = contents(&data).unwrap();
        let decoded: Tag = fastnbt::from_bytes(&raw[0]).unwrap();
        assert_eq!(decoded["components"], Value::Compound(Tag::new()));
        assert_eq!(decoded["count"], Value::Int(1));
    }

    #[test]
    fn malformed_second_slot_refuses_the_entire_batch() {
        let mut data = Tag::new();
        set_slot(
            &mut data,
            Slot::Template,
            Some(marked("minecraft:paper", 2)),
        );
        set_slot(
            &mut data,
            Slot::Addition,
            Some(marked("minecraft:stick", 0)),
        );
        assert!(contents(&data).is_none());
        data.insert("Addition".into(), Value::Int(1));
        assert!(contents(&data).is_none());
    }
}
