//! The Crafting Grid's real 3x3 matrix (`CraftingGridBlockEntity`'s `matrix`).
//! Its items are the player's; the saved `craft::Pattern` mirrors them as
//! one-item copies for recipe matching and the Polymorph selection.

use crate::{craft::Pattern, stack::Stack};
use fastnbt::Value;
use moddedmc_api::{
    Pos,
    content::{EntitySnapshot, World},
};
use std::collections::HashMap;

type Compound = HashMap<String, Value>;
const KEY: &str = "refinedstorage_matrix";
pub const SLOTS: usize = 9;

#[derive(Clone, Debug, Default)]
pub struct Matrix {
    pub items: [Option<Stack>; SLOTS],
}

fn same(a: &Option<Stack>, b: &Option<Stack>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => a.same_item(b) && a.count == b.count,
        _ => false,
    }
}

fn counted(stack: &Stack, count: u32) -> Option<Stack> {
    if count == 0 {
        return None;
    }
    Stack::parse(&stack.with_count(count)?)
}

impl Matrix {
    pub fn same(&self, other: &Self) -> bool {
        self.items.iter().zip(&other.items).all(|(a, b)| same(a, b))
    }

    pub fn is_empty(&self) -> bool {
        self.items.iter().all(Option::is_none)
    }

    pub fn decode(root: &Compound) -> Option<Self> {
        let Some(saved) = root.get(KEY) else {
            return Some(Self::default());
        };
        let Value::List(entries) = saved else {
            return None;
        };
        if entries.len() != SLOTS {
            return None;
        }
        let mut items: [Option<Stack>; SLOTS] = std::array::from_fn(|_| None);
        for (cell, entry) in items.iter_mut().zip(entries) {
            let Value::Compound(fields) = entry else {
                return None;
            };
            if !fields.is_empty() {
                *cell = Some(Stack::parse(&fastnbt::to_bytes(fields).ok()?)?);
            }
        }
        Some(Self { items })
    }

    pub fn encode(&self, root: &mut Compound) -> Option<()> {
        let entries = self
            .items
            .iter()
            .map(|item| match item {
                None => Some(Value::Compound(Compound::new())),
                Some(stack) => fastnbt::from_bytes(&stack.raw).ok().map(Value::Compound),
            })
            .collect::<Option<Vec<_>>>()?;
        root.insert(KEY.into(), Value::List(entries));
        Some(())
    }

    /// Mirrors the items into `pattern`; a changed cell drops the selection.
    pub fn sync(&self, pattern: &mut Pattern) {
        for (index, item) in self.items.iter().enumerate() {
            let mirrored = &pattern.slots[index];
            let unchanged = match (item, mirrored) {
                (None, None) => true,
                (Some(item), Some(mirrored)) => item.same_item(mirrored),
                _ => false,
            };
            if !unchanged {
                pattern.set(index, item.as_ref());
            }
        }
    }

    /// `CraftingGridResultSlot.doTake`. A cell with a remainder loses one item
    /// and takes the remainder back, merging with what is left or handing it to
    /// `leftover`. Any other cell loses one item unless it held more than one
    /// or `refill` took a replacement from the network.
    pub fn take(
        &mut self,
        remainders: &[Option<Stack>; SLOTS],
        mut refill: impl FnMut(&Stack) -> bool,
        leftover: &mut Vec<Stack>,
    ) -> Option<()> {
        for (cell, remainder) in self.items.iter_mut().zip(remainders) {
            let Some(item) = cell.take() else {
                continue;
            };
            if let Some(remainder) = remainder {
                let left = counted(&item, item.count - 1);
                *cell = match left {
                    None => Some(remainder.clone()),
                    Some(left) if left.same_item(remainder) => {
                        Some(counted(remainder, remainder.count + left.count)?)
                    }
                    Some(left) => {
                        leftover.push(remainder.clone());
                        Some(left)
                    }
                };
            } else if item.count > 1 || !refill(&item) {
                *cell = counted(&item, item.count - 1);
            } else {
                *cell = Some(item);
            }
        }
        Some(())
    }
}

/// The block's matrix and its mirrored pattern.
pub fn load(world: World<'_>, pos: Pos) -> Option<(Matrix, Pattern)> {
    let snapshot = world.entity_snapshot(pos)?;
    decode(&snapshot.nbt)
}

pub fn decode(nbt: &[u8]) -> Option<(Matrix, Pattern)> {
    let root: Compound = fastnbt::from_bytes(nbt).ok()?;
    let matrix = Matrix::decode(&root)?;
    let mut pattern = Pattern::decode(&root)?;
    // A ghost pattern saved before the matrix held real items is not the player's.
    matrix.sync(&mut pattern);
    Some((matrix, pattern))
}

/// `before`'s NBT with the matrix and its mirror replaced.
pub fn replacement(before: &EntitySnapshot, matrix: &Matrix) -> Option<Vec<u8>> {
    let mut root: Compound = fastnbt::from_bytes(&before.nbt).ok()?;
    let mut pattern = Pattern::decode(&root)?;
    matrix.sync(&mut pattern);
    matrix.encode(&mut root)?;
    pattern.encode(&mut root)?;
    fastnbt::to_bytes(&root).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, count: i32) -> Stack {
        Stack::parse(
            &fastnbt::to_bytes(&Compound::from([
                ("id".into(), Value::String(id.into())),
                ("count".into(), Value::Int(count)),
            ]))
            .unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn taking_refills_last_items_and_returns_remainders() {
        let mut matrix = Matrix::default();
        matrix.items[0] = Some(item("minecraft:milk_bucket", 1));
        matrix.items[1] = Some(item("minecraft:sugar", 1));
        matrix.items[2] = Some(item("minecraft:egg", 3));
        matrix.items[3] = Some(item("minecraft:wheat", 1));
        let mut remainders: [Option<Stack>; SLOTS] = Default::default();
        remainders[0] = Some(item("minecraft:bucket", 1));
        let mut leftover = Vec::new();
        // The network holds sugar but no wheat.
        matrix
            .take(
                &remainders,
                |stack| stack.id == "minecraft:sugar",
                &mut leftover,
            )
            .unwrap();
        let ids: Vec<_> = matrix
            .items
            .iter()
            .map(|cell| cell.as_ref().map(|stack| (stack.id.as_str(), stack.count)))
            .collect();
        assert_eq!(ids[0], Some(("minecraft:bucket", 1)));
        assert_eq!(ids[1], Some(("minecraft:sugar", 1)));
        assert_eq!(ids[2], Some(("minecraft:egg", 2)));
        assert_eq!(ids[3], None);
        assert!(leftover.is_empty());
        // A remainder that differs from what is left goes to the player.
        let mut stacked = Matrix::default();
        stacked.items[0] = Some(item("minecraft:milk_bucket", 2));
        stacked.take(&remainders, |_| false, &mut leftover).unwrap();
        assert_eq!(stacked.items[0].as_ref().unwrap().count, 1);
        assert_eq!(leftover.len(), 1);
    }
}
