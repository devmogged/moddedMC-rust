//! Exact, bounded recipe placement on a finite managed input grid.
use pumpkin_data::{item::Item, item_stack::ItemStack};

const MAX_INPUTS: usize = 9;

/// Each group holds one exact item/component template and the total available count.
struct Group {
    stack: ItemStack,
    count: usize,
}

fn groups(inputs: &[ItemStack], player: &[ItemStack]) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for stack in inputs.iter().chain(player).filter(|s| !s.is_empty()) {
        if let Some(group) = groups
            .iter_mut()
            .find(|g| g.stack.are_items_and_components_equal(stack))
        {
            group.count += usize::from(stack.item_count);
        } else {
            groups.push(Group {
                stack: stack.copy_with_count(1),
                count: usize::from(stack.item_count),
            });
        }
    }
    groups
}

fn augment(
    slot: usize,
    edges: &[Vec<usize>],
    owners: &mut [Option<usize>],
    seen: &mut [bool],
) -> bool {
    for &copy in &edges[slot] {
        if std::mem::replace(&mut seen[copy], true) {
            continue;
        }
        if owners[copy].is_none_or(|owner| augment(owner, edges, owners, seen)) {
            owners[copy] = Some(slot);
            return true;
        }
    }
    false
}

/// A capacitated bipartite match, represented by at most nine copies of each group.
/// Augmenting paths preserve narrow tag choices when a broad alternative overlaps.
fn assignment(
    groups: &[Group],
    ingredients: &[Vec<&'static Item>],
    batch: u8,
    accepts: &impl Fn(usize, &ItemStack, u8) -> bool,
) -> Option<Vec<Option<usize>>> {
    let mut copies = Vec::new();
    for (index, group) in groups.iter().enumerate() {
        if group.stack.get_max_stack_size() >= batch {
            copies.extend(std::iter::repeat_n(
                index,
                (group.count / usize::from(batch)).min(ingredients.len()),
            ));
        }
    }
    let mut owners = vec![None; copies.len()];
    let mut edges = Vec::with_capacity(ingredients.len());
    for (slot, alternatives) in ingredients.iter().enumerate() {
        edges.push(
            copies
                .iter()
                .enumerate()
                .filter_map(|(copy, &g)| {
                    let item = &groups[g].stack;
                    (alternatives.contains(&item.item) && accepts(slot, item, batch))
                        .then_some(copy)
                })
                .collect::<Vec<_>>(),
        );
    }
    for (slot, alternatives) in ingredients.iter().enumerate() {
        if !alternatives.is_empty()
            && !augment(slot, &edges, &mut owners, &mut vec![false; copies.len()])
        {
            return None;
        }
    }
    let mut result = vec![None; ingredients.len()];
    for (copy, owner) in owners.into_iter().enumerate() {
        if let Some(slot) = owner {
            result[slot] = Some(copies[copy]);
        }
    }
    Some(result)
}

fn debit(stacks: &mut [ItemStack], template: &ItemStack, mut count: u8) -> u8 {
    if count == 0 {
        return 0;
    }
    for stack in stacks
        .iter_mut()
        .filter(|s| s.are_items_and_components_equal(template))
    {
        let take = count.min(stack.item_count);
        stack.decrement(take);
        if stack.is_empty() {
            stack.clear();
        }
        count -= take;
        if count == 0 {
            break;
        }
    }
    count
}

fn return_to_player(player: &mut [ItemStack], mut stack: ItemStack) -> bool {
    for target in player.iter_mut() {
        if !target.are_items_and_components_equal(&stack) {
            continue;
        }
        let take = stack.item_count.min(
            target
                .get_max_stack_size()
                .saturating_sub(target.item_count),
        );
        target.increment(take);
        stack.decrement(take);
        if stack.is_empty() {
            return true;
        }
    }
    for target in player.iter_mut().filter(|s| s.is_empty()) {
        let take = stack.item_count.min(stack.get_max_stack_size());
        *target = stack.copy_with_count(take);
        stack.decrement(take);
        if stack.is_empty() {
            return true;
        }
    }
    stack.is_empty()
}

pub struct Placement {
    pub input: Vec<ItemStack>,
    pub player: Vec<ItemStack>,
}

/// A rejected plan has no side effects. Existing ingredient stacks are used first;
/// only unused inputs are returned to the main inventory, and never dropped.
pub fn plan(
    inputs: &[ItemStack],
    player: &[ItemStack],
    ingredients: &[Vec<&'static Item>],
    batch: u8,
    accepts: &impl Fn(usize, &ItemStack, u8) -> bool,
) -> Option<Placement> {
    if batch == 0
        || ingredients.is_empty()
        || ingredients.len() > MAX_INPUTS
        || inputs.len() < ingredients.len()
        || ingredients.iter().all(Vec::is_empty)
    {
        return None;
    }
    let groups = groups(inputs, player);
    let assigned = assignment(&groups, ingredients, batch, accepts)?;
    let mut old = inputs.to_vec();
    let mut next_player = player.to_vec();
    let mut next_inputs = vec![ItemStack::EMPTY.clone(); inputs.len()];
    for (slot, group) in assigned.into_iter().enumerate() {
        if let Some(group) = group {
            let stack = &groups[group].stack;
            let rest = debit(&mut old, stack, batch);
            if debit(&mut next_player, stack, rest) != 0 {
                return None;
            }
            next_inputs[slot] = stack.copy_with_count(batch);
        }
    }
    for remaining in old.into_iter().filter(|s| !s.is_empty()) {
        if !return_to_player(&mut next_player, remaining) {
            return None;
        }
    }
    Some(Placement {
        input: next_inputs,
        player: next_player,
    })
}

/// Vanilla normal placement increments an already-matching grid by one batch.
/// Shapeless grids may contain their matching stacks in any order.
pub fn current_batch(
    inputs: &[ItemStack],
    ingredients: &[Vec<&'static Item>],
    shaped: bool,
) -> Option<u8> {
    let occupied = inputs.iter().filter(|s| !s.is_empty()).collect::<Vec<_>>();
    let nonempty = ingredients.iter().filter(|g| !g.is_empty()).count();
    if occupied.len() != nonempty || nonempty == 0 {
        return None;
    }
    if shaped {
        if inputs
            .iter()
            .enumerate()
            .any(|(i, s)| match ingredients.get(i) {
                Some(group) if !group.is_empty() => s.is_empty() || !group.contains(&s.item),
                _ => !s.is_empty(),
            })
        {
            return None;
        }
    } else {
        // Each occupied slot is distinct, even when two stacks have the same item.
        let single = occupied
            .iter()
            .map(|s| Group {
                stack: s.copy_with_count(1),
                count: 1,
            })
            .collect::<Vec<_>>();
        assignment(&single, ingredients, 1, &|_, _, _| true)?;
    }
    occupied.iter().map(|s| s.item_count).min()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn overlap_repeated_inputs_and_exact_counts() {
        let a = &Item::IRON_INGOT;
        let b = &Item::GOLD_INGOT;
        let empty = ItemStack::EMPTY.clone();
        let input = vec![empty.clone(); 3];
        let player = vec![ItemStack::new(4, a), ItemStack::new(2, b), empty];
        let recipe = vec![vec![a, b], vec![a], vec![a]];
        let placed = plan(&input, &player, &recipe, 2, &|_, _, _| true).unwrap();
        assert_eq!(
            placed
                .input
                .iter()
                .map(|s| (s.item, s.item_count))
                .collect::<Vec<_>>(),
            vec![(b, 2), (a, 2), (a, 2)]
        );
        assert!(placed.player.iter().all(ItemStack::is_empty));
        assert!(plan(&input, &player, &recipe, 3, &|_, _, _| true).is_none());
        assert_eq!(current_batch(&placed.input, &recipe, false), Some(2));
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn replacement_returns_inputs_or_rejects_without_loss() {
        let old = [ItemStack::new(5, &Item::DIAMOND), ItemStack::EMPTY.clone()];
        let full = [
            ItemStack::new(64, &Item::IRON_INGOT),
            ItemStack::new(64, &Item::GOLD_INGOT),
        ];
        let recipe = vec![vec![&Item::IRON_INGOT]];
        assert!(plan(&old, &full, &recipe, 1, &|_, _, _| true).is_none());
        let result = plan(&old, &full, &recipe, 64, &|_, _, _| true).unwrap();
        assert_eq!(result.input[0].item_count, 64);
        assert_eq!(result.player[0].item, &Item::DIAMOND);
        assert_eq!(result.player[0].item_count, 5);
        assert_eq!(result.player[1].item_count, 64);
        assert!(plan(&old, &full, &recipe, 64, &|_, _, _| false).is_none());
    }
}
