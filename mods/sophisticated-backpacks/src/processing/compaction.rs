use super::{
    Bag, COMPACTING_SHAPES, CompactingShapes, PAGE, PAGE_SIZE, Plan, Stack, World, amount,
    crafting, filters, item_id, ordinary_recipe, safe_stack, same_item, same_stack, shape_grid,
    stack_effects, stacks, with_amount,
};

fn compacting_definition(
    input: &[u8],
    advanced: bool,
    allow_non_reversible: bool,
    matches: &impl Fn(u8, &[Vec<u8>]) -> Vec<crafting::RecipeMatch>,
) -> Option<(u32, crafting::RecipeMatch)> {
    compacting_definition_with_shapes(
        input,
        advanced,
        allow_non_reversible,
        matches,
        COMPACTING_SHAPES.get_or_init(CompactingShapes::default),
    )
}

fn compacting_definition_with_shapes(
    input: &[u8],
    advanced: bool,
    allow_non_reversible: bool,
    matches: &impl Fn(u8, &[Vec<u8>]) -> Vec<crafting::RecipeMatch>,
    shapes: &CompactingShapes,
) -> Option<(u32, crafting::RecipeMatch)> {
    if !safe_stack(input) {
        return None;
    }
    let one = with_amount(input, 1)?;
    let id = item_id(input)?;
    // Java chooses a definition independently of available ingredients or space:
    // full shapes precede configured item-specific and general reversible shapes.
    let vanilla = ["111/111/111", "11/11"]
        .into_iter()
        .map(|shape| (shape, false));
    let configured = shapes.shapes(&id).map(|shape| (shape, true));
    for (shape, custom) in vanilla.chain(configured) {
        let Some((side, count, grid)) = shape_grid(shape, advanced, &one) else {
            continue;
        };
        let reversible = |recipe: &crafting::RecipeMatch| {
            with_amount(&recipe.result, 1).is_some_and(|result| {
                matches(1, &[result]).iter().any(|inverse| {
                    ordinary_recipe(inverse)
                        && same_item(&inverse.result, input)
                        && amount(&inverse.result) == Some(count)
                })
            })
        };
        let mut recipes = matches(side, &grid).into_iter().filter(ordinary_recipe);
        let Some(first) = recipes.next() else {
            continue;
        };
        let recipe = if reversible(&first) {
            first
        } else {
            recipes.find(reversible).unwrap_or(first)
        };
        if same_item(&recipe.result, input)
            || (!reversible(&recipe) && (!allow_non_reversible || custom))
            || (!custom && compacting_loop(input, with_amount(&recipe.result, 1)?, matches))
        {
            continue;
        }
        return Some((count, recipe));
    }
    None
}

fn compacting_resource_matches(native: &impl filters::Native, a: &[u8], b: &[u8]) -> bool {
    item_id(a).is_some_and(|id| item_id(b) == Some(id))
        && (same_item(a, b) || native.components(a, b, true, true) == Some(true))
}

fn compact_plan(
    items: &[Stack],
    slot: usize,
    count: u32,
    recipe: crafting::RecipeMatch,
    remainder: impl Fn(&[u8]) -> Option<Vec<u8>>,
    matches: impl Fn(&[u8], &[u8]) -> bool,
) -> Option<Plan> {
    let input = items.get(slot)?.as_deref()?;
    let one = with_amount(input, 1)?;
    let mut left = count;
    let mut debits = Vec::new();
    for (slot, stack) in items.iter().enumerate() {
        if let Some(raw) = stack.as_deref().filter(|raw| matches(raw, input)) {
            let take = left.min(amount(raw)?);
            debits.push((slot, take));
            left -= take;
            if left == 0 {
                break;
            }
        }
    }
    if left != 0 {
        return None;
    }
    let mut outputs = vec![recipe.result];
    if let Some(rest) = remainder(&one).filter(|raw| !raw.is_empty()) {
        outputs.extend(std::iter::repeat_n(rest, count as usize));
    }
    Some(Plan { debits, outputs })
}

fn compacting_loop(
    input: &[u8],
    result: Vec<u8>,
    matches: &impl Fn(u8, &[Vec<u8>]) -> Vec<crafting::RecipeMatch>,
) -> bool {
    let mut pending = vec![result];
    let mut visited: Vec<Vec<u8>> = Vec::new();
    while let Some(raw) = pending.pop() {
        if same_item(&raw, input) {
            return true;
        }
        if visited.iter().any(|old| same_item(old, &raw)) {
            continue;
        }
        if visited.len() >= 30 {
            return true;
        }
        for side in [2, 3] {
            if let Some(next) = matches(side, &vec![raw.clone(); usize::from(side * side)])
                .into_iter()
                .find(ordinary_recipe)
                .and_then(|recipe| with_amount(&recipe.result, 1))
            {
                pending.push(next);
            }
        }
        visited.push(raw);
    }
    false
}

fn compacting_filters(bag: &Bag, in_gui: bool) -> Vec<(bool, filters::Filter)> {
    bag.upgrades
        .iter()
        .flatten()
        .filter_map(|raw| {
            let (kind, advanced, _) = filters::kind(raw)?;
            if kind != filters::Kind::Compacting {
                return None;
            }
            let filter = filters::Filter::read(raw)?;
            (filter.enabled && (!in_gui || filter.compact_in_gui)).then_some((advanced, filter))
        })
        .collect()
}

fn compact_for_slot(
    bag: &Bag,
    slot: usize,
    policies: &[(bool, filters::Filter)],
    native: &impl filters::Native,
    matches: impl Fn(u8, &[Vec<u8>]) -> Vec<crafting::RecipeMatch>,
    remainder: impl Fn(&[u8]) -> Option<Vec<u8>>,
    max: impl Fn(&[u8]) -> Option<u32>,
) -> Option<Vec<Stack>> {
    let input = bag.items.get(slot)?.as_deref()?;
    // Core InventoryHandler.java:110 calls every insert response; a failed
    // transaction in CompactingUpgradeWrapper.java:93–134 must not block
    // the next installed upgrade.
    policies.iter().find_map(|(advanced, filter)| {
        if filter.matches(input, &bag.items, &bag.settings, native) != Some(true) {
            return None;
        }
        let (count, recipe) =
            compacting_definition(input, *advanced, filter.compact_non_reversible, &matches)?;
        compact_plan(&bag.items, slot, count, recipe, &remainder, |a, b| {
            compacting_resource_matches(native, a, b)
        })?
        .apply_matching(
            &bag.items,
            |a, b| compacting_resource_matches(native, a, b),
            &max,
        )
    })
}

fn compacting_recipes(
    craft: crafting::Crafting,
    world: World<'_>,
    side: u8,
    grid: &[Vec<u8>],
) -> Vec<crafting::RecipeMatch> {
    craft
        .enumerate_recipes(world, side, side, grid, crafting::MAX_CRAFTING_CHOICES)
        .map(|choices| choices.matches)
        .unwrap_or_else(|| {
            craft
                .match_recipe(world, side, side, grid)
                .into_iter()
                .collect()
        })
}

pub(crate) fn can_compact(
    world: World<'_>,
    raw: &[u8],
    advanced: bool,
    non_reversible: bool,
) -> bool {
    crafting::require().ok().is_some_and(|craft| {
        compacting_definition(raw, advanced, non_reversible, &|side, grid| {
            compacting_recipes(craft, world, side, grid)
        })
        .is_some()
    })
}

fn queue_compact(bag: &mut Bag, slot: usize, gui: bool) {
    bag.pending_compact
        .entry(slot)
        .and_modify(|old| *old &= gui)
        .or_insert(gui);
}

fn grew(old: &Stack, new: &Stack) -> bool {
    new.as_deref().is_some_and(|new| {
        old.as_deref()
            .is_none_or(|old| !same_item(old, new) || amount(new) > amount(old))
    })
}

pub(crate) fn has_insert_compaction(bag: &Bag) -> bool {
    bag.upgrades
        .iter()
        .flatten()
        .any(|raw| filters::kind(raw).is_some_and(|(kind, _, _)| kind == filters::Kind::Compacting))
}

pub(crate) fn schedule_insert_compaction(bag: &mut Bag, before: &[Stack]) {
    if compacting_filters(bag, false).is_empty() {
        return;
    }
    for i in 0..bag.items.len().min(before.len()) {
        if grew(&before[i], &bag.items[i]) {
            queue_compact(bag, i, false);
        }
    }
}

pub(crate) fn schedule_gui_compaction(
    world: World<'_>,
    bag: &mut Bag,
    page: u8,
    before: &[Stack],
    after: &[Stack],
) {
    if compacting_filters(bag, false).is_empty() {
        return;
    }
    let start = usize::from(if page == PAGE { 0 } else { page }) * PAGE_SIZE;
    if !compacting_filters(bag, true).is_empty() {
        for (i, (old, new)) in before.iter().zip(after).enumerate() {
            if !same_stack(old, new) {
                queue_compact(bag, start + i, true);
            }
        }
    }
    let mut previous = bag.items.clone();
    if let Some(slots) = previous.get_mut(start..start + before.len()) {
        slots.clone_from_slice(before);
        schedule_extraction_compaction(world, bag, &previous);
    }
}

fn extracted_compacting_output(before: &[Stack], after: &[Stack], output: &[u8]) -> bool {
    let Some(output_id) = item_id(output) else {
        return false;
    };
    before.iter().zip(after).any(|(old, new)| {
        grew(new, old) && old.as_deref().and_then(item_id).as_ref() == Some(&output_id)
    })
}

// A full source slot that could not insert its output is retried when that
// output is extracted, even when ordinary GUI compaction is disabled.
pub(crate) fn schedule_extraction_compaction(world: World<'_>, bag: &mut Bag, before: &[Stack]) {
    let policies = compacting_filters(bag, false);
    if policies.is_empty()
        || !before
            .iter()
            .zip(&bag.items)
            .any(|(old, new)| grew(new, old))
    {
        return;
    }
    let (Ok(craft), Ok(native)) = (crafting::require(), stacks::require()) else {
        return;
    };
    let lookup = |side, grid: &[Vec<u8>]| compacting_recipes(craft, world, side, grid);
    let base = stack_effects::base_limit(&bag.upgrades);
    let max = |raw: &[u8]| {
        Some(stack_effects::limit(
            &item_id(raw)?,
            native.info(raw)?.max_count,
            base,
        ))
    };
    for slot in 0..bag.items.len() {
        let Some(raw) = bag.items[slot].as_deref() else {
            continue;
        };
        if amount(raw) < max(raw) || max(raw).is_none() {
            continue;
        }
        let retry = policies.iter().any(|(advanced, filter)| {
            if filter.matches(raw, &bag.items, &bag.settings, &native) != Some(true) {
                return false;
            }
            compacting_definition(raw, *advanced, filter.compact_non_reversible, &lookup)
                .is_some_and(|(count, recipe)| {
                    extracted_compacting_output(before, &bag.items, &recipe.result)
                        && compact_plan(
                            before,
                            slot,
                            count,
                            recipe,
                            |raw| craft.remainder(raw),
                            |a, b| compacting_resource_matches(&native, a, b),
                        )
                        .is_some_and(|plan| {
                            plan.apply_matching(
                                before,
                                |a, b| compacting_resource_matches(&native, a, b),
                                max,
                            )
                            .is_none()
                        })
                })
        });
        if retry {
            queue_compact(bag, slot, false);
        }
    }
}

/// Drain only slots queued by inventory changes, including new outputs.
/// Unrelated pre-existing contents are never scanned for compaction on open.
pub fn automatic_compaction(world: World<'_>, bag: &mut Bag) -> bool {
    if bag.pending_compact.is_empty() {
        return false;
    }
    let (Ok(craft), Ok(stacks)) = (crafting::require(), stacks::require()) else {
        return false;
    };
    let lookup = |side, grid: &[Vec<u8>]| compacting_recipes(craft, world, side, grid);
    let remainder = |raw: &[u8]| craft.remainder(raw);
    let base = stack_effects::base_limit(&bag.upgrades);
    let max = |raw: &[u8]| {
        Some(stack_effects::limit(
            &item_id(raw)?,
            stacks.info(raw)?.max_count,
            base,
        ))
    };
    let mut changed = false;
    for _ in 0..64 {
        let Some((slot, gui)) = bag.pending_compact.pop_first() else {
            break;
        };
        changed = true;
        if bag.infinity() != 0 {
            continue;
        }
        let policies = compacting_filters(bag, gui);
        let Some(next) = compact_for_slot(bag, slot, &policies, &stacks, lookup, remainder, max)
        else {
            continue;
        };
        let before = std::mem::replace(&mut bag.items, next);
        schedule_insert_compaction(bag, &before);
        // Repeat the original definition until there are insufficient items.
        if bag
            .items
            .get(slot)
            .and_then(Option::as_deref)
            .is_some_and(|raw| {
                before[slot]
                    .as_deref()
                    .is_some_and(|old| compacting_resource_matches(&stacks, raw, old))
            })
        {
            queue_compact(bag, slot, gui);
        } else if let Some(raw) = before[slot].as_deref()
            && let Some(other) = bag.items.iter().position(|item| {
                item.as_deref()
                    .is_some_and(|item| compacting_resource_matches(&stacks, item, raw))
            })
        {
            queue_compact(bag, other, gui);
        }
    }
    changed
}
