//! Fabric ItemGridScrollingStrategy: move one exact resource, not a whole mouse-click stack.
use super::{Entry, Grid, Stack, disk, player_storage};
use moddedmc_api::{inventory_menu::GhostClick, player_transactions::InventorySnapshot};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    InventoryToGrid,
    GridToInventory,
    GridToCursor,
}

pub(super) struct Move {
    pub(super) resource: Stack,
    pub(super) cursor: Vec<u8>,
    pub(super) slots: Vec<player_storage::Edit>,
}

impl Mode {
    pub(super) fn from_button(button: i32) -> Option<Self> {
        use moddedmc_api::abi;
        match button {
            abi::MENU_CATALOGUE_WHEEL_FROM_INVENTORY => Some(Self::InventoryToGrid),
            abi::MENU_CATALOGUE_WHEEL_TO_INVENTORY => Some(Self::GridToInventory),
            abi::MENU_CATALOGUE_WHEEL_TO_CURSOR => Some(Self::GridToCursor),
            _ => None,
        }
    }

    pub(super) fn inserts(self) -> bool {
        self == Self::InventoryToGrid
    }

    fn destination(current: &[u8], item: &Stack, limit: u32) -> Option<Vec<u8>> {
        if current.is_empty() {
            return (limit != 0).then(|| item.with_count(1))?;
        }
        let current = Stack::parse(current)?;
        (current.same_item(item) && current.count < limit)
            .then(|| current.with_count(current.count + 1))?
    }

    fn physical(
        self,
        saved: &InventorySnapshot,
        item: &Stack,
        slot: usize,
        limit: u32,
    ) -> Option<player_storage::Edit> {
        let before = saved.slots.get(slot)?;
        let current = Stack::parse(before)?;
        if !current.same_item(item) {
            return None;
        }
        let after = if self.inserts() {
            if current.count == 1 {
                Vec::new()
            } else {
                current.with_count(current.count - 1)?
            }
        } else {
            Self::destination(before, item, limit)?
        };
        Some(player_storage::Edit {
            slot: slot as u32,
            before: before.clone(),
            after,
        })
    }

    fn plan(
        self,
        saved: &InventorySnapshot,
        item: &Stack,
        slot: Option<usize>,
        device: Option<u32>,
        limit: u32,
    ) -> Option<Move> {
        let one = Stack::parse(&item.with_count(1)?)?;
        let mut cursor = saved.cursor.clone();
        let edits = match (self, slot) {
            (Self::GridToCursor, None) => {
                cursor = Self::destination(&cursor, item, limit)?;
                Vec::new()
            }
            (Self::GridToCursor, Some(_)) => return None,
            (_, Some(slot)) => {
                if slot >= 36 || Some(slot as u32) == device {
                    return None;
                }
                vec![self.physical(saved, item, slot, limit)?]
            }
            (Self::InventoryToGrid, None) => {
                let edit = (0..36)
                    .filter(|&i| Some(i as u32) != device)
                    .find_map(|i| self.physical(saved, item, i, limit))?;
                vec![edit]
            }
            (Self::GridToInventory, None) => {
                let inventory = saved
                    .slots
                    .get(..36)?
                    .iter()
                    .map(|b| (!b.is_empty()).then(|| b.clone()))
                    .collect::<Vec<_>>();
                player_storage::plan_up_to(&inventory, &one, limit)?.0
            }
        };
        Some(Move {
            resource: one,
            cursor,
            slots: edits,
        })
    }
}

impl Grid {
    pub(super) fn plan_wheel(
        &self,
        mode: Mode,
        ctx: &GhostClick<'_>,
        saved: &InventorySnapshot,
        disk: &mut disk::Disk,
        device: Option<u32>,
        api: crate::Runtime,
    ) -> Option<Move> {
        let raw = ctx.stack?;
        let shown = Stack::parse(raw)?;
        let limit = api.stacks.info(raw)?.max_count;
        if let Some(slot) = ctx.player_slot {
            let actual = Stack::parse(saved.slots.get(slot)?)?;
            if !actual.same_item(&shown) || actual.count != shown.count {
                return None;
            }
        } else {
            let Entry::Stored(sample, count) = self.entries.get(ctx.slot?)? else {
                return None;
            };
            if !shown.same_item(sample)
                || *count == 0
                || shown.count != (*count).min(u64::from(limit)) as u32
            {
                return None;
            }
        }
        if super::is_item(&shown.id) {
            return None;
        }
        let result = mode.plan(saved, &shown, ctx.player_slot, device, limit)?;
        let changed = if mode.inserts() {
            disk.insert(&result.resource, 1)
        } else {
            disk.withdraw(&result.resource, 1)
        };
        (changed == 1).then_some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fastnbt::Value;

    fn marked(marker: i32, count: u32) -> Option<Stack> {
        use crate::settings::Compound;
        let mut key = Stack::of("minecraft:diamond")?.key;
        key.insert(
            "components".into(),
            Value::Compound(Compound::from([(
                "minecraft:custom_data".into(),
                Value::Compound(Compound::from([("Marker".into(), Value::Int(marker))])),
            )])),
        );
        key.insert("count".into(), Value::Int(i32::try_from(count).ok()?));
        Stack::parse(&fastnbt::to_bytes(&key).ok()?)
    }

    #[test]
    fn exact_wheel_resource_merges_only_into_the_chosen_physical_end() -> Result<(), &'static str> {
        let item = marked(6, 1).ok_or("sample")?;
        let mut saved = InventorySnapshot {
            slots: vec![Vec::new(); 41],
            selected: 0,
            cursor: Vec::new(),
        };
        saved.slots[1] = marked(7, 8).ok_or("other component")?.raw;
        saved.slots[2] = marked(6, 4).ok_or("same component")?.raw;
        let offer = Mode::InventoryToGrid
            .plan(&saved, &item, None, Some(0), 64)
            .ok_or("source")?;
        assert_eq!(offer.slots[0].slot, 2);
        assert_eq!(
            Stack::parse(&offer.slots[0].after)
                .ok_or("remainder")?
                .count,
            3
        );
        assert!(
            Mode::InventoryToGrid
                .plan(&saved, &item, Some(1), Some(0), 64)
                .is_none()
        );
        assert!(
            Mode::GridToInventory
                .plan(&saved, &item, Some(2), Some(2), 64)
                .is_none()
        );
        let dst = Mode::GridToInventory
            .plan(&saved, &item, Some(2), Some(0), 64)
            .ok_or("destination")?;
        assert_eq!(Stack::parse(&dst.slots[0].after).ok_or("credit")?.count, 5);
        saved.cursor = marked(6, 63).ok_or("cursor")?.raw;
        let cursor = Mode::GridToCursor
            .plan(&saved, &item, None, Some(0), 64)
            .ok_or("cursor merge")?;
        assert_eq!(
            Stack::parse(&cursor.cursor).ok_or("cursor result")?.count,
            64
        );
        saved.cursor = cursor.cursor;
        assert!(
            Mode::GridToCursor
                .plan(&saved, &item, None, Some(0), 64)
                .is_none()
        );
        saved.cursor = saved.slots[1].clone();
        assert!(
            Mode::GridToCursor
                .plan(&saved, &item, None, Some(0), 64)
                .is_none()
        );
        Ok(())
    }
}
