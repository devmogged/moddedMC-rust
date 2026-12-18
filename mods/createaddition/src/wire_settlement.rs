//! Detached spool inventory exchange for a reciprocal wire edit.
use fastnbt::Value;
use moddedmc_api::{entities::Entity, player_transactions::SlotEdit, stacks::ItemStacks};
use std::collections::HashMap;

type Compound = HashMap<String, Value>;
type Inventory = [Vec<u8>; 41];

const OFF_HAND: usize = 40;
const MAIN_SLOTS: std::ops::Range<usize> = 0..36;

pub(super) struct SpoolInventory {
    before: Inventory,
    after: Inventory,
    active: usize,
    overflow: Option<Vec<u8>>,
}

impl SpoolInventory {
    pub fn for_click(
        player: Entity<'_>,
        main_hand: bool,
        creative: bool,
        held: &[u8],
        cleared: Compound,
        refund: Vec<u8>,
        stacks: ItemStacks,
    ) -> Option<Self> {
        let selected = usize::try_from(player.player_selected_slot()?).ok()?;
        if selected >= 9 {
            return None;
        }
        let active = if main_hand { selected } else { OFF_HAND };
        let mut before: Inventory = std::array::from_fn(|slot| {
            player
                .player_inventory_stack(slot as u32)
                .unwrap_or_default()
        });
        // Both snapshots must describe the physical hand. The transaction
        // also compares the host's staged stack and actual selected slot.
        before[active] = held.to_vec();
        let refund_id = item_id(&refund)?;
        Self::prepare(
            before,
            selected,
            active,
            creative,
            cleared,
            refund.clone(),
            |candidate| {
                item_id(candidate).is_some_and(|id| id == refund_id)
                    && stacks
                        .info(candidate)
                        .is_some_and(|info| info.count < info.max_count)
                    && stacks.matches_components(candidate, &refund, true, true) == Some(true)
            },
        )
    }

    fn prepare(
        before: Inventory,
        selected: usize,
        active: usize,
        creative: bool,
        cleared: Compound,
        refund: Vec<u8>,
        can_merge: impl Fn(&[u8]) -> bool,
    ) -> Option<Self> {
        if selected >= 9 || !(active == selected || active == OFF_HAND) || refund.is_empty() {
            return None;
        }
        let mut after = before.clone();
        after[active] = change_count(cleared, if creative { 0 } else { -1 })?;
        let overflow = if creative {
            None
        } else if let Some(slot) = [selected, OFF_HAND]
            .into_iter()
            .chain(MAIN_SLOTS)
            .find(|&slot| !after[slot].is_empty() && can_merge(&after[slot]))
        {
            after[slot] = change_count(fastnbt::from_bytes(&after[slot]).ok()?, 1)?;
            None
        } else if let Some(slot) = MAIN_SLOTS.into_iter().find(|&slot| after[slot].is_empty()) {
            after[slot] = refund;
            None
        } else {
            Some(refund)
        };
        Some(Self {
            before,
            after,
            active,
            overflow,
        })
    }

    pub fn edits(&self) -> Vec<SlotEdit<'_>> {
        self.before
            .iter()
            .zip(&self.after)
            .enumerate()
            .filter(|(slot, (before, after))| *slot == self.active || before != after)
            .map(|(slot, (expected, replacement))| SlotEdit {
                slot: slot as u32,
                expected,
                replacement,
            })
            .collect()
    }

    pub fn overflow(&self) -> Option<&[u8]> {
        self.overflow.as_deref()
    }
}

fn item_id(stack: &[u8]) -> Option<String> {
    let data: Compound = fastnbt::from_bytes(stack).ok()?;
    let Value::String(id) = data.get("id")? else {
        return None;
    };
    Some(id.clone())
}

fn change_count(mut data: Compound, delta: i32) -> Option<Vec<u8>> {
    let Value::Int(count) = data.get_mut("count")? else {
        return None;
    };
    if *count <= 0 {
        return None;
    }
    *count = count.checked_add(delta)?;
    if *count == 0 {
        Some(Vec::new())
    } else {
        fastnbt::to_bytes(&data).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fastnbt::nbt;

    fn item(id: &str, count: i32) -> Vec<u8> {
        fastnbt::to_bytes(&nbt!({"id": id, "count": count})).unwrap()
    }

    fn input(count: i32) -> Compound {
        fastnbt::from_bytes(&item("createaddition:copper_spool", count)).unwrap()
    }

    fn decoded(bytes: &[u8]) -> Compound {
        fastnbt::from_bytes(bytes).unwrap()
    }

    #[test]
    fn offhand_debit_never_uses_an_identical_selected_stack() {
        let mut before: Inventory = std::array::from_fn(|_| Vec::new());
        let spool = item("createaddition:copper_spool", 2);
        before[1] = spool.clone();
        before[OFF_HAND] = spool.clone();
        let refund = item("createaddition:spool", 1);
        let plan = SpoolInventory::prepare(before, 1, OFF_HAND, false, input(2), refund, |_| false)
            .unwrap();
        assert_eq!(
            plan.edits().iter().map(|e| e.slot).collect::<Vec<_>>(),
            [0, 40]
        );
        assert_eq!(plan.after[1], spool);
        assert_eq!(decoded(&plan.after[OFF_HAND])["count"], Value::Int(1));
        assert_eq!(
            item_id(&plan.after[0]).as_deref(),
            Some("createaddition:spool")
        );
    }

    #[test]
    fn merge_is_component_aware_and_preserves_the_neighboring_stack() {
        let mut before: Inventory = std::array::from_fn(|_| Vec::new());
        before[0] = item("createaddition:copper_spool", 2);
        let candidate = item("createaddition:spool", 7);
        let marked = fastnbt::to_bytes(&nbt!({
            "id": "createaddition:spool", "count": 7i32,
            "components": {"minecraft:custom_name": "Keep"}
        }))
        .unwrap();
        before[5] = marked.clone();
        before[11] = candidate.clone();
        let plan = SpoolInventory::prepare(
            before,
            0,
            0,
            false,
            input(2),
            item("createaddition:spool", 1),
            |value| value == candidate,
        )
        .unwrap();
        assert_eq!(plan.after[5], marked);
        assert_eq!(decoded(&plan.after[11])["count"], Value::Int(8));
        assert!(plan.overflow().is_none());
    }

    #[test]
    fn last_spool_frees_its_slot_and_full_inventory_publishes_one_refund() {
        let blocked = item("minecraft:stone", 64);
        let refund = item("createaddition:spool", 1);
        for count in [1, 2] {
            let mut before = std::array::from_fn(|_| blocked.clone());
            before[4] = item("createaddition:copper_spool", count);
            let plan =
                SpoolInventory::prepare(before, 4, 4, false, input(count), refund.clone(), |_| {
                    false
                })
                .unwrap();
            if count == 1 {
                assert_eq!(plan.after[4], refund);
                assert!(plan.overflow().is_none());
            } else {
                assert_eq!(decoded(&plan.after[4])["count"], Value::Int(1));
                assert_eq!(plan.overflow(), Some(refund.as_slice()));
            }
            assert_eq!(plan.edits().len(), 1);
        }
    }

    #[test]
    fn creative_clears_only_selection_and_has_no_refund() {
        let mut before: Inventory = std::array::from_fn(|_| Vec::new());
        before[6] = fastnbt::to_bytes(&nbt!({
            "id": "createaddition:copper_spool", "count": 3i32,
            "components": {"minecraft:custom_data": {"node": 1i32}}
        }))
        .unwrap();
        let plan = SpoolInventory::prepare(
            before,
            6,
            6,
            true,
            input(3),
            item("createaddition:spool", 1),
            |_| false,
        )
        .unwrap();
        assert_eq!(plan.edits().len(), 1);
        assert_eq!(decoded(&plan.after[6])["count"], Value::Int(3));
        assert!(!decoded(&plan.after[6]).contains_key("components"));
        assert!(plan.overflow().is_none());
    }
}
