//! TileCradle keeps nine actual items. A link operates on the items inside
//! each carrier in holder order. Never persist a second copy in the network.

use crate::{RUNTIME, Runtime, stack::Stack};
use fastnbt::Value;
use moddedmc_api::{
    Pos,
    abi::{MAX_BLOCK_ENTITY_BYTES, MAX_STACK_BYTES},
    content::{EntitySnapshot, World},
    multi_entity_cas::Participant,
    services::item_storage,
};
use std::collections::HashMap;

type Compound = HashMap<String, Value>;
pub const HOLDERS: usize = crate::release_layouts::CRADLE_HOLDERS;
const SHULKER_SLOTS: usize = 27;
const CONTAINER: &str = "minecraft:container";
pub type Slots = [Option<Vec<u8>>; HOLDERS];

fn read_slots<const N: usize>(contents: Option<&Value>) -> Option<[Option<Vec<u8>>; N]> {
    let mut slots = std::array::from_fn(|_| None);
    let Some(contents) = contents else {
        return Some(slots);
    };
    let Value::List(items) = contents else {
        return None;
    };
    if items.len() > N {
        return None;
    }
    for entry in items {
        let Value::Compound(fields) = entry else {
            return None;
        };
        let (Value::Int(slot), Value::Compound(item)) = (fields.get("slot")?, fields.get("item")?)
        else {
            return None;
        };
        let raw = fastnbt::to_bytes(item).ok()?;
        if fields.len() != 2
            || Stack::parse(&raw).is_none()
            || slots
                .get_mut(usize::try_from(*slot).ok()?)?
                .replace(raw)
                .is_some()
        {
            return None;
        }
    }
    Some(slots)
}

fn write_slots(slots: &[Option<Vec<u8>>]) -> Option<Value> {
    let mut items = Vec::new();
    for (slot, raw) in slots.iter().enumerate() {
        if let Some(raw) = raw {
            let saved: Compound = fastnbt::from_bytes(raw).ok()?;
            items.push(Value::Compound(Compound::from([
                ("slot".into(), Value::Int(slot as i32)),
                ("item".into(), Value::Compound(saved)),
            ])));
        }
    }
    Some(Value::List(items))
}

pub fn holders(nbt: &[u8]) -> Option<Slots> {
    let root: Compound = fastnbt::from_bytes(nbt).ok()?;
    let stacks = read_slots::<HOLDERS>(root.get("holder"))?;
    for raw in stacks.iter().flatten() {
        if Stack::parse(raw)?.count != u32::from(crate::release_layouts::CRADLE_HOLDER_LIMIT) {
            return None;
        }
    }
    Some(stacks)
}

pub fn encode(before: &[u8], slots: &Slots) -> Option<Vec<u8>> {
    let mut root: Compound = fastnbt::from_bytes(before).ok()?;
    root.insert("holder".into(), write_slots(slots)?);
    let bytes = fastnbt::to_bytes(&root).ok()?;
    (bytes.len() <= MAX_BLOCK_ENTITY_BYTES).then_some(bytes)
}

fn is_shulker(api: Runtime, item: &Stack) -> bool {
    item.id.starts_with("minecraft:")
        && api.stacks.in_tag(&item.raw, "minecraft:shulker_boxes") == Some(true)
}

fn shulker_slots(item: &Stack) -> Option<[Option<Vec<u8>>; SHULKER_SLOTS]> {
    let contents = match item.key.get("components") {
        None => None,
        Some(Value::Compound(parts))
            if !parts.contains_key("minecraft:container_loot")
                && !parts.contains_key("!minecraft:container") =>
        {
            parts.get(CONTAINER)
        }
        _ => return None,
    };
    read_slots(contents)
}

pub fn accepts(raw: &[u8]) -> bool {
    let Some(api) = RUNTIME.get().copied() else {
        return false;
    };
    let Some(item) = Stack::parse(raw)
        .filter(|item| item.count == u32::from(crate::release_layouts::CRADLE_HOLDER_LIMIT))
    else {
        return false;
    };
    if is_shulker(api, &item) {
        shulker_slots(&item).is_some()
    } else {
        item_storage::for_item(&item.id)
            .and_then(|provider| provider.inspect(raw))
            .is_some()
    }
}

/// Disks expose one row per resource, not one allocation per stored item.
#[derive(Default)]
pub struct View {
    pub rows: Vec<(Stack, u64)>,
    pub filled: u64,
    pub total: u64,
}

fn sample(raw: &[u8]) -> Option<Compound> {
    let one = Stack::parse(raw)?;
    if one.count != u32::from(crate::release_layouts::CRADLE_HOLDER_LIMIT) {
        return None;
    }
    Some(one.key)
}

pub fn view(world: World<'_>, position: Pos) -> Option<View> {
    let api = RUNTIME.get().copied()?;
    let snapshot = super::snapshot(world, position)?;
    let mut view = View::default();
    for raw in holders(&snapshot.nbt)?.into_iter().flatten() {
        let item = Stack::parse(&raw)?;
        if is_shulker(api, &item) {
            let slots = shulker_slots(&item)?;
            view.total += SHULKER_SLOTS as u64;
            for contained in slots.into_iter().flatten() {
                let stack = Stack::parse(&contained)?;
                view.filled += 1;
                let count = u64::from(stack.count);
                view.rows.push((stack, count));
            }
        } else if let Some(provider) = item_storage::for_item(&item.id) {
            let Some(disk) = provider.inspect(&raw) else {
                continue;
            };
            view.total += disk.capacity.min(i32::MAX as u64);
            let mut used = 0u64;
            for (bytes, amount) in disk.items {
                let stack = Stack::parse(&bytes)?;
                let limit = api.stacks.info(&bytes)?.max_count;
                let count = amount.min(u64::from(limit)) as u32;
                let visible = Stack::parse(&stack.with_count(count)?)?;
                used = used.checked_add(amount)?;
                view.rows.push((visible, amount));
            }
            view.filled += used.min(i32::MAX as u64);
        }
    }
    Some(view)
}

fn change_shulker(
    api: Runtime,
    mut carrier: Stack,
    item: &Stack,
    amount: u32,
    insert: bool,
) -> Option<(u32, Vec<u8>)> {
    if insert && is_shulker(api, item) {
        return None;
    }
    let mut slots = shulker_slots(&carrier)?;
    let limit = api.stacks.info(&item.raw)?.max_count;
    let mut left = amount;
    // ItemHandlerHelper.insertItemStacked merges compatible stacks first.
    for slot in &mut slots {
        if left == 0 {
            break;
        }
        let Some(raw) = slot else { continue };
        let stack = Stack::parse(raw)?;
        if !stack.same_item(item) {
            continue;
        }
        let moved = left.min(if insert {
            limit.saturating_sub(stack.count)
        } else {
            stack.count
        });
        if moved == 0 {
            continue;
        }
        let count = if insert {
            stack.count + moved
        } else {
            stack.count - moved
        };
        *slot = if count == 0 {
            None
        } else {
            Some(stack.with_count(count)?)
        };
        left -= moved;
    }
    for slot in &mut slots {
        if insert && left != 0 && slot.is_none() {
            let moved = left.min(limit);
            *slot = Some(item.with_count(moved)?);
            left -= moved;
        }
    }
    if left == amount {
        return None;
    }
    let Value::Compound(parts) = carrier
        .key
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    if slots.iter().any(Option::is_some) {
        parts.insert(CONTAINER.into(), write_slots(&slots)?);
    } else {
        parts.remove(CONTAINER);
    }
    let updated = carrier.with_count(1)?;
    (updated.len() <= MAX_STACK_BYTES).then_some((amount - left, updated))
}

pub struct Edit {
    pub position: Pos,
    pub before: EntitySnapshot,
    pub after: Vec<u8>,
    pub moved: u32,
}

impl Edit {
    pub fn participant(&self) -> Participant<'_> {
        Participant {
            position: self.position,
            expected: &self.before,
            replacement: &self.after,
        }
    }
}

/// Compute a full replacement against one fresh incarnation. Only the caller
/// knows whether the counterparty is a player, machine or saved crafting grid.
pub fn plan(
    world: World<'_>,
    position: Pos,
    item: &Stack,
    amount: u32,
    insert: bool,
) -> Option<Edit> {
    let api = RUNTIME.get().copied()?;
    let before = super::snapshot(world, position)?;
    let mut slots = holders(&before.nbt)?;
    let one = item.with_count(1)?;
    let mut left = amount;
    for slot in slots.iter_mut().flatten() {
        if left == 0 {
            break;
        }
        let carrier = Stack::parse(slot)?;
        let id = carrier.id.clone();
        let result = if is_shulker(api, &carrier) {
            change_shulker(api, carrier, item, left, insert)
        } else {
            item_storage::for_item(&id)
                .and_then(|provider| provider.plan(slot, &one, left, insert, sample))
        };
        if let Some((n, after)) = result {
            let next = Stack::parse(&after)?;
            if next.id != id || next.count != 1 || n == 0 || n > left {
                return None;
            }
            left -= n;
            *slot = after;
        }
    }
    let moved = amount.checked_sub(left)?;
    if moved == 0 {
        return None;
    }
    let after = encode(&before.nbt, &slots)?;
    Some(Edit {
        position,
        before,
        after,
        moved,
    })
}

#[test]
fn sparse_carriers_preserve_unrelated_data_and_refuse_ambiguous_slots() {
    use fastnbt::nbt;
    let entry = |slot: i32| {
        nbt!({
            "slot": slot,
            "item": {"id": "minecraft:blue_shulker_box", "count": 1,
                "components": {"minecraft:custom_data": {"Owner": "tester"}}}
        })
    };
    let saved =
        |entries: Vec<Value>| fastnbt::to_bytes(&nbt!({"other": 47, "holder": entries})).unwrap();
    let original = saved(vec![entry(8)]);
    let mut slots = holders(&original).unwrap();
    slots.swap(8, 0);
    let updated = encode(&original, &slots).unwrap();
    let actual: Value = fastnbt::from_bytes(&updated).unwrap();
    assert_eq!(
        actual,
        fastnbt::from_bytes::<Value>(&saved(vec![entry(0)])).unwrap()
    );
    for invalid in [vec![entry(8), entry(8)], vec![entry(9)], vec![entry(-1)]] {
        assert!(holders(&saved(invalid)).is_none());
    }
}
