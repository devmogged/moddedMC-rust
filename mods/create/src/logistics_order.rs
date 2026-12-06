//! Package order fragments and reassembly for Create 6.0.10.
use crate::{
    belt_inventory::{count, with_count},
    filtering::same_item,
    logistics_package as package,
};
use fastnbt::Value;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Serialize, Deserialize)]
struct Requested {
    item_stack: Value,
    count: i32,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Requests {
    entries: Vec<Requested>,
}

#[derive(Clone, Serialize, Deserialize)]
struct CraftRequest {
    pattern: Requests,
    count: i32,
}

#[derive(Clone, Serialize, Deserialize)]
struct Context {
    ordered_stacks: Requests,
    ordered_crafts: Vec<CraftRequest>,
}

fn decode_context(value: &Value) -> Option<Context> {
    let bytes = fastnbt::to_bytes(value).ok()?;
    fastnbt::from_bytes(&bytes).ok().or_else(|| {
        Some(Context {
            ordered_stacks: fastnbt::from_bytes(&bytes).ok()?,
            ordered_crafts: Vec::new(),
        })
    })
}

pub(crate) fn package_pattern(item: &Value) -> Vec<Value> {
    let pattern = package::order(item)
        .and_then(|order| decode_context(&order.order_context?))
        .and_then(|context| {
            let [craft]: [CraftRequest; 1] = context.ordered_crafts.try_into().ok()?;
            Some(craft)
        })
        .map(|craft| craft.pattern.entries);
    pattern
        .filter(|entries| entries.len() <= package::SLOTS)
        .into_iter()
        .flatten()
        .filter_map(|entry| fastnbt::to_bytes(&entry).ok())
        .filter_map(|entry| fastnbt::from_bytes(&entry).ok())
        .collect()
}

fn encode_context(context: &Context) -> Option<Value> {
    fastnbt::from_bytes(&fastnbt::to_bytes(context).ok()?).ok()
}

fn take(totals: &mut [(Value, i32)], sample: &Value, amount: i32) -> Option<()> {
    let (_, available) = totals
        .iter_mut()
        .find(|(item, _)| same_item(item, sample, true))?;
    if amount < 0 || *available < amount {
        return None;
    }
    *available -= amount;
    Some(())
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Order {
    pub order_id: i32,
    pub link_index: i32,
    pub is_final_link: bool,
    pub fragment_index: i32,
    pub is_final: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order_context: Option<Value>,
}

/// Every link and fragment must be present exactly once. Reject contradictory
/// terminal markers and out-of-range metadata instead of consuming extra boxes.
pub(crate) fn complete(boxes: &[Value]) -> Option<Order> {
    let mut links = BTreeMap::<i32, BTreeMap<i32, Order>>::new();
    let mut id = None;
    for item in boxes {
        let order = package::order(item)?;
        if order.order_id == -1
            || !(0..1000).contains(&order.link_index)
            || !(0..1000).contains(&order.fragment_index)
            || id.is_some_and(|id| id != order.order_id)
        {
            return None;
        }
        id = Some(order.order_id);
        if links
            .entry(order.link_index)
            .or_default()
            .insert(order.fragment_index, order)
            .is_some()
        {
            return None;
        }
    }
    let mut terminal = None;
    for (link, (index, fragments)) in links.iter().enumerate() {
        if *index != link as i32 {
            return None;
        }
        let last_link = link + 1 == links.len();
        for (fragment, (index, order)) in fragments.iter().enumerate() {
            if *index != fragment as i32
                || order.is_final_link != last_link
                || order.is_final != (fragment + 1 == fragments.len())
            {
                return None;
            }
            if let Some(context) = &order.order_context {
                terminal = Some(context.clone());
            }
        }
    }
    Some(Order {
        order_id: id?,
        link_index: 0,
        is_final_link: true,
        fragment_index: 0,
        is_final: true,
        order_context: terminal,
    })
}

/// Merge identical stacks, preserve every count and component, and split into
/// legal stack sizes. Craft-context partitioning is handled separately.
pub(crate) fn repack(boxes: &[Value], max: impl Fn(&Value) -> Option<i32>) -> Option<Vec<Value>> {
    let order = complete(boxes)?;
    let context = match &order.order_context {
        Some(value) => Some(decode_context(value)?),
        None => None,
    };
    let mut totals: Vec<(Value, i32)> = Vec::new();
    for item in boxes {
        for stack in package::contents(item)? {
            if count(stack) > max(stack)? {
                return None;
            }
            if let Some((_, total)) = totals
                .iter_mut()
                .find(|(sample, _)| same_item(sample, stack, true))
            {
                *total = total.checked_add(count(stack))?;
            } else {
                totals.push((stack.clone(), count(stack)));
            }
        }
    }
    let address = package::address(boxes.last()?);
    let mut packages = Vec::new();
    let mut output = Vec::new();
    if let Some(context) = &context {
        for recipe in &context.ordered_crafts {
            if recipe.count < 0
                || recipe.count > 1000
                || recipe.pattern.entries.len() > package::SLOTS
            {
                return None;
            }
            let slots: Vec<_> = recipe
                .pattern
                .entries
                .iter()
                .enumerate()
                .filter(|(_, entry)| {
                    crate::processing_recipes::item_id(&entry.item_stack)
                        .is_some_and(|id| id != "minecraft:air")
                })
                .map(|(slot, entry)| (slot, with_count(&entry.item_stack, 1)))
                .collect();
            if slots.is_empty() {
                continue;
            }
            for _ in 0..recipe.count {
                let mut trial = totals.clone();
                if slots
                    .iter()
                    .any(|(_, stack)| take(&mut trial, stack, 1).is_none())
                {
                    break;
                }
                totals = trial;
                let mut item = package::make_package(&[slots[0].1.clone()], address)?;
                package::replace_slots(
                    &mut item,
                    slots.iter().map(|(slot, stack)| (*slot, stack)),
                )?;
                let mut craft_order = order.clone();
                craft_order.order_id = crate::belt_inventory::next_int(i32::MAX as u32);
                craft_order.order_context = Some(encode_context(&Context {
                    ordered_stacks: Requests::default(),
                    ordered_crafts: vec![CraftRequest {
                        pattern: recipe.pattern.clone(),
                        count: 1,
                    }],
                })?);
                package::set_order(&mut item, &craft_order)?;
                packages.push(item);
            }
        }
        if packages.is_empty() {
            for request in &context.ordered_stacks.entries {
                if request.count < 0 {
                    return None;
                }
                if let Some((stack, total)) = totals
                    .iter_mut()
                    .find(|(stack, _)| same_item(stack, &request.item_stack, true))
                {
                    let mut remaining = request.count.min(*total);
                    let limit = max(stack)?;
                    if limit <= 0 {
                        return None;
                    }
                    *total -= remaining;
                    while remaining > 0 {
                        let n = remaining.min(limit);
                        output.push(with_count(stack, n));
                        remaining -= n;
                    }
                }
            }
        }
    }
    for (stack, mut total) in totals {
        let limit = max(&stack)?;
        if limit <= 0 || total < 0 {
            return None;
        }
        while total > 0 {
            let n = total.min(limit);
            output.push(with_count(&stack, n));
            total -= n;
        }
    }
    let chunks = output.chunks(package::SLOTS);
    let chunk_count = chunks.len();
    for (index, chunk) in chunks.enumerate() {
        let mut item = package::make_package(chunk, address)?;
        let mut outbound = order.clone();
        if index + 1 != chunk_count {
            outbound.order_context = None;
        }
        package::set_order(&mut item, &outbound)?;
        packages.push(item);
    }
    (!packages.is_empty()).then_some(packages)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fragment(link: i32, index: i32, final_link: bool, final_fragment: bool, n: i32) -> Value {
        let stack = fastnbt::nbt!({"id":"minecraft:stone","count":n});
        let mut item = package::make_package(&[stack], "Depot").unwrap();
        package::set_order(
            &mut item,
            &Order {
                order_id: 42,
                link_index: link,
                is_final_link: final_link,
                fragment_index: index,
                is_final: final_fragment,
                order_context: None,
            },
        )
        .unwrap();
        item
    }
    #[test]
    fn missing_and_duplicate_fragments_are_rejected() {
        let a = fragment(0, 0, false, true, 32);
        let b = fragment(1, 0, true, false, 64);
        let c = fragment(1, 1, true, true, 17);
        assert!(complete(&[a.clone(), c.clone()]).is_none());
        assert!(complete(&[a.clone(), b.clone(), b.clone(), c.clone()]).is_none());
        assert!(complete(&[c.clone(), a.clone(), b.clone()]).is_some());
        let out = repack(&[a, b, c], |_| Some(64)).unwrap();
        let counts: Vec<_> = out
            .iter()
            .flat_map(|b| package::contents(b).unwrap())
            .map(count)
            .collect();
        assert_eq!(counts, vec![64, 49]);
        assert_eq!(package::address(&out[0]), "Depot");
    }
}
