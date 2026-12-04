use fastnbt::Value;
use moddedmc_api::{entities::Entity, player_transactions::SlotEdit};
use std::collections::HashMap;

pub(crate) type Stack = HashMap<String, Value>;
pub(crate) const OFFHAND: u32 = 40;

pub(crate) fn id(stack: &Stack) -> Option<&str> {
    match stack.get("id")? {
        Value::String(id) => Some(id),
        _ => None,
    }
}

pub(crate) fn take(stack: &mut Stack, amount: i32) -> Option<()> {
    let Value::Int(count) = stack.get_mut("count")? else {
        return None;
    };
    if amount <= 0 || !(amount..=99).contains(count) {
        return None;
    }
    *count -= amount;
    if *count == 0 {
        stack.clear();
    }
    Some(())
}

#[derive(Clone)]
pub(crate) struct Slot {
    pub index: u32,
    pub before: Vec<u8>,
    pub stack: Stack,
}

impl Slot {
    pub fn read(player: Entity<'_>, index: u32) -> Option<Self> {
        let before = player.player_inventory_stack(index)?;
        let stack = fastnbt::from_bytes(&before).ok()?;
        Some(Self {
            index,
            before,
            stack,
        })
    }

    pub fn debit(self, amount: i32) -> Option<Debit> {
        let Self {
            index,
            before,
            mut stack,
        } = self;
        take(&mut stack, amount)?;
        let after = if stack.is_empty() {
            Vec::new()
        } else {
            fastnbt::to_bytes(&stack).ok()?
        };
        Some(Debit {
            index,
            before,
            after,
        })
    }
}

pub(crate) struct Debit {
    index: u32,
    before: Vec<u8>,
    after: Vec<u8>,
}

impl Debit {
    pub fn edit(&self) -> SlotEdit<'_> {
        SlotEdit {
            slot: self.index,
            expected: &self.before,
            replacement: &self.after,
        }
    }
}
