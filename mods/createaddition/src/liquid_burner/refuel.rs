//! One survival fuel debit and its real saved burner transition.
use super::{Burner, STACKS, Spec, Tag};
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable,
    block_output::CellEdit,
    content::EntitySnapshot,
    interaction::UseBlock,
    multi_entity_cas::{self, PlayerCellSettlement},
    player_transactions::SlotEdit,
};
use std::sync::OnceLock;

static TX: OnceLock<PlayerCellSettlement> = OnceLock::new();
const OFF_HAND: u32 = 40;

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = TX.set(multi_entity_cas::require_player_cells()?);
    Ok(())
}

fn item_id(bytes: &[u8]) -> Option<String> {
    let item: Tag = fastnbt::from_bytes(bytes).ok()?;
    match item.get("id")? {
        Value::String(id) => Some(id.clone()),
        _ => None,
    }
}

pub(super) fn with_count(bytes: &[u8], count: u32) -> Option<Vec<u8>> {
    if count == 0 {
        return Some(Vec::new());
    }
    let mut item: Tag = fastnbt::from_bytes(bytes).ok()?;
    item.insert("count".into(), Value::Int(i32::try_from(count).ok()?));
    fastnbt::to_bytes(&item).ok()
}

pub(super) fn commit(
    args: &UseBlock<'_>,
    old: &EntitySnapshot,
    mut data: Tag,
    burner: &Burner,
    spec: Spec,
    held: &[u8],
    remainder: &[u8],
) -> Option<()> {
    let actor = args.player?;
    let selected = actor.player_selected_slot()?;
    if !args.with_item || !actor.may_build() || selected >= 9 || args.state != old.state {
        return None;
    }
    let active = if args.main_hand { selected } else { OFF_HAND };
    let stacks = STACKS.get()?;
    let input = stacks.info(held)?;
    if input.count == 0 || input.count > input.max_count {
        return None;
    }
    let after = if input.count == 1 {
        remainder.to_vec()
    } else {
        with_count(held, input.count - 1)?
    };

    let mut extra = None;
    let mut overflow = Vec::new();
    if input.count > 1 && !remainder.is_empty() {
        let returned = stacks.info(remainder)?;
        let returned_id = item_id(remainder)?;
        if returned.count == 0 || returned.count > returned.max_count {
            return None;
        }
        // Match native Inventory.add: try exact merges in selected/offhand
        // preference before using the first empty main-inventory slot.
        let candidates = [selected, OFF_HAND].into_iter().chain(0..36);
        let target = candidates.filter(|&slot| slot != active).find_map(|slot| {
            let current = actor.player_inventory_stack(slot)?;
            let item = stacks.info(&current)?;
            let sum = item.count.checked_add(returned.count)?;
            if item_id(&current)? != returned_id
                || sum > item.max_count
                || stacks.matches_components(&current, remainder, true, true) != Some(true)
            {
                return None;
            }
            Some((slot, with_count(&current, sum)?, current))
        });
        extra = target.or_else(|| {
            (0..36).filter(|&slot| slot != active).find_map(|slot| {
                let current = actor.player_inventory_stack(slot).unwrap_or_default();
                current
                    .is_empty()
                    .then(|| (slot, remainder.to_vec(), current))
            })
        });
        if extra.is_none() {
            overflow.push(remainder);
        }
    }
    let mut inventory = vec![SlotEdit {
        slot: active,
        expected: held,
        replacement: &after,
    }];
    if let Some((slot, replacement, expected)) = &extra {
        inventory.push(SlotEdit {
            slot: *slot,
            expected,
            replacement,
        });
    }
    burner.save(&mut data);
    let next = fastnbt::to_bytes(&data).ok()?;
    TX.get()?
        .compare(
            args.world,
            actor,
            &inventory,
            &[CellEdit {
                position: args.position,
                state: old.state,
                incarnation: old.incarnation,
                expected: Some(&old.nbt),
                replacement_state: spec.state()?,
                replacement: Some(&next),
            }],
            &overflow,
        )
        .then_some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_fuel_debit_preserves_marked_components_and_exhausts_last_item() {
        let item = Tag::from([
            (
                "id".to_owned(),
                Value::String("minecraft:water_bucket".to_owned()),
            ),
            ("count".to_owned(), Value::Int(2)),
            (
                "components".to_owned(),
                Value::Compound(Tag::from([(
                    "minecraft:custom_data".to_owned(),
                    Value::Compound(Tag::from([("FuelProof".to_owned(), Value::Int(4101))])),
                )])),
            ),
        ]);
        let raw = fastnbt::to_bytes(&item).unwrap();
        let replacement: Tag = fastnbt::from_bytes(&with_count(&raw, 1).unwrap()).unwrap();
        assert_eq!(replacement["count"], Value::Int(1));
        assert_eq!(replacement["components"], item["components"]);
        assert!(with_count(&raw, 0).unwrap().is_empty());
    }
}
