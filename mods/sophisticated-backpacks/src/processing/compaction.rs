use super::{
    Bag, COMPACTING_SHAPES, CompactingShapes, PAGE, PAGE_SIZE, Plan, Stack, Value, World, amount,
    crafting, filters, grid_stack, item_id, ordinary_recipe, ordinary_serializer, safe_stack,
    same_item, same_stack, shape_grid, stack_effects, stack_fields, stacks, station_recipe_stack,
    with_amount,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum MaterialDomain {
    Vanilla,
    RegisteredPlain,
}

// Reuse the existing native registered workshop/grid admission, with a
// stricter compaction resource: no raw patch or foreign top-level fields,
// annotations, private carriers or owned upgrade payloads.
fn plain_registered(raw: &[u8]) -> bool {
    let Some(fields) = stack_fields(raw) else {
        return false;
    };
    matches!(fields.get("id"), Some(Value::String(id)) if !id.starts_with("minecraft:"))
        && matches!(fields.get("count"), Some(Value::Int(count)) if *count > 0)
        && fields
            .keys()
            .all(|key| matches!(key.as_str(), "id" | "count" | "components"))
        && fields
            .get("components")
            .is_none_or(|patch| matches!(patch, Value::Compound(parts) if parts.is_empty()))
        && station_recipe_stack(raw)
        && grid_stack(raw)
}

impl MaterialDomain {
    fn of(raw: &[u8]) -> Option<Self> {
        if safe_stack(raw) {
            Some(Self::Vanilla)
        } else {
            plain_registered(raw).then_some(Self::RegisteredPlain)
        }
    }

    fn admits(self, raw: &[u8]) -> bool {
        match self {
            Self::Vanilla => safe_stack(raw),
            Self::RegisteredPlain => plain_registered(raw),
        }
    }

    fn recipe(self, recipe: &crafting::RecipeMatch) -> bool {
        match self {
            Self::Vanilla => ordinary_recipe(recipe),
            Self::RegisteredPlain => {
                ordinary_serializer(recipe)
                    && recipe.id.as_ref().is_some_and(|id| !id.is_empty())
                    && plain_registered(&recipe.result)
            }
        }
    }

    fn matches(self, native: &impl filters::Native, a: &[u8], b: &[u8]) -> bool {
        (self == Self::Vanilla || (self.admits(a) && self.admits(b)))
            && compacting_resource_matches(native, a, b)
    }
}

// The existing Plan deals with one physical cargo image. Until native
// registered compaction is qualified with reserved slots, do not use the
// new material domain when Memory or a Mob Catcher owns a slot, or when the
// local bag contains nested cargo. The legacy vanilla processor is unchanged.
fn registered_bag_admits(bag: &Bag) -> bool {
    bag.valid()
        && bag.infinity() == 0
        && !bag.has_inception()
        && !bag.has_children()
        && bag.captured_mobs.is_empty()
        && bag.settings.memory.is_empty()
}

// A missing or truncated registered catalogue is not an empty recipe choice.
type Recipes = Option<Vec<crafting::RecipeMatch>>;

fn registered_definition(
    input: &[u8],
    advanced: bool,
    matches: &impl Fn(u8, &[Vec<u8>]) -> Recipes,
) -> Option<(u32, crafting::RecipeMatch)> {
    let domain = MaterialDomain::RegisteredPlain;
    let one = with_amount(input, 1)?;
    // Only a complete, unique standard square (three-by-three before
    // two-by-two) and one exact inverse qualify. Configured/nonreversible
    // registered shapes are deliberately not added.
    for side in [3, 2] {
        if side == 3 && !advanced {
            continue;
        }
        let count = u32::from(side * side);
        let grid = vec![one.clone(); count as usize];
        let mut choices = matches(side, &grid)?;
        if choices.is_empty() {
            continue;
        }
        if choices.len() != 1 {
            return None;
        }
        let recipe = choices.pop()?;
        if !domain.recipe(&recipe)
            || amount(&recipe.result) != Some(1)
            || same_item(&recipe.result, input)
        {
            return None;
        }
        let result = with_amount(&recipe.result, 1)?;
        let inverse = matches(1, std::slice::from_ref(&result))?;
        if inverse.len() != 1
            || !domain.recipe(&inverse[0])
            || !same_item(&inverse[0].result, input)
            || amount(&inverse[0].result) != Some(count)
            || compacting_loop(input, result, matches, domain)
        {
            return None;
        }
        return Some((count, recipe));
    }
    None
}

fn compacting_definition(
    input: &[u8],
    advanced: bool,
    allow_non_reversible: bool,
    matches: &impl Fn(u8, &[Vec<u8>]) -> Recipes,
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
    matches: &impl Fn(u8, &[Vec<u8>]) -> Recipes,
    shapes: &CompactingShapes,
) -> Option<(u32, crafting::RecipeMatch)> {
    if MaterialDomain::of(input)? == MaterialDomain::RegisteredPlain {
        return registered_definition(input, advanced, matches);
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
                matches(1, &[result]).is_some_and(|choices| {
                    choices.iter().any(|inverse| {
                        ordinary_recipe(inverse)
                            && same_item(&inverse.result, input)
                            && amount(&inverse.result) == Some(count)
                    })
                })
            })
        };
        let mut recipes = matches(side, &grid)?.into_iter().filter(ordinary_recipe);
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
            || (!custom
                && compacting_loop(
                    input,
                    with_amount(&recipe.result, 1)?,
                    matches,
                    MaterialDomain::Vanilla,
                ))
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
    let domain = MaterialDomain::of(input)?;
    let one = with_amount(input, 1)?;
    if domain == MaterialDomain::RegisteredPlain
        && (!domain.recipe(&recipe)
            || amount(&recipe.result) != Some(1)
            || remainder(&with_amount(&recipe.result, 1)?).is_some_and(|raw| !raw.is_empty()))
    {
        return None;
    }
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
        if domain == MaterialDomain::RegisteredPlain {
            return None;
        }
        outputs.extend(std::iter::repeat_n(rest, count as usize));
    }
    Some(Plan { debits, outputs })
}

fn compacting_loop(
    input: &[u8],
    result: Vec<u8>,
    matches: &impl Fn(u8, &[Vec<u8>]) -> Recipes,
    domain: MaterialDomain,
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
            let Some(choices) = matches(side, &vec![raw.clone(); usize::from(side * side)]) else {
                return true;
            };
            if domain == MaterialDomain::RegisteredPlain && choices.len() > 1 {
                return true;
            }
            if let Some(next) = choices
                .into_iter()
                .find(|recipe| domain.recipe(recipe))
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
    matches: impl Fn(MaterialDomain, u8, &[Vec<u8>]) -> Recipes,
    remainder: impl Fn(&[u8]) -> Option<Vec<u8>>,
    max: impl Fn(&[u8]) -> Option<u32>,
) -> Option<Vec<Stack>> {
    let input = bag.items.get(slot)?.as_deref()?;
    let domain = MaterialDomain::of(input)?;
    if domain == MaterialDomain::RegisteredPlain && !registered_bag_admits(bag) {
        return None;
    }
    // Core InventoryHandler.java:110 calls every insert response; a failed
    // transaction in CompactingUpgradeWrapper.java:93–134 must not block
    // the next installed upgrade.
    policies.iter().find_map(|(advanced, filter)| {
        if filter.matches(input, &bag.items, &bag.settings, native) != Some(true) {
            return None;
        }
        let (count, recipe) = compacting_definition(
            input,
            *advanced,
            filter.compact_non_reversible,
            &|side, grid| matches(domain, side, grid),
        )?;
        compact_plan(&bag.items, slot, count, recipe, &remainder, |a, b| {
            domain.matches(native, a, b)
        })?
        .apply_matching_admitted(
            &bag.items,
            |a, b| domain.matches(native, a, b),
            &max,
            |raw| domain.admits(raw),
        )
    })
}

fn compacting_recipes(
    craft: crafting::Crafting,
    world: World<'_>,
    domain: MaterialDomain,
    side: u8,
    grid: &[Vec<u8>],
) -> Recipes {
    let choices = craft.enumerate_recipes(world, side, side, grid, crafting::MAX_CRAFTING_CHOICES);
    if domain == MaterialDomain::RegisteredPlain {
        let choices = choices.filter(|choices| !choices.truncated)?.matches;
        if let [recipe] = choices.as_slice() {
            // Re-resolve the actual selected native definition and its
            // per-cell remainders, including recipe-specific finishers.
            // The new domain never discards or synthesizes a remainder.
            let placement = craft.match_selected_placement(world, side, side, grid, recipe)?;
            if placement.recipe.id != recipe.id
                || placement.recipe.serializer != recipe.serializer
                || placement.recipe.result != recipe.result
                || placement.cells.len() != grid.len()
                || !grid.iter().zip(&placement.cells).all(|(raw, cell)| {
                    item_id(raw).is_some_and(|id| cell.alternatives.contains(&id))
                        && cell.remainder.is_none()
                })
            {
                return None;
            }
        }
        return Some(choices);
    }
    Some(choices.map(|choices| choices.matches).unwrap_or_else(|| {
        craft
            .match_recipe(world, side, side, grid)
            .into_iter()
            .collect()
    }))
}

pub(crate) fn can_compact(
    world: World<'_>,
    raw: &[u8],
    advanced: bool,
    non_reversible: bool,
) -> bool {
    let Some(domain) = MaterialDomain::of(raw) else {
        return false;
    };
    crafting::require().ok().is_some_and(|craft| {
        compacting_definition(raw, advanced, non_reversible, &|side, grid| {
            compacting_recipes(craft, world, domain, side, grid)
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
    let lookup =
        |domain, side, grid: &[Vec<u8>]| compacting_recipes(craft, world, domain, side, grid);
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
        let Some(domain) = MaterialDomain::of(raw) else {
            continue;
        };
        if domain == MaterialDomain::RegisteredPlain && !registered_bag_admits(bag) {
            continue;
        }
        let retry = policies.iter().any(|(advanced, filter)| {
            if filter.matches(raw, &bag.items, &bag.settings, &native) != Some(true) {
                return false;
            }
            compacting_definition(
                raw,
                *advanced,
                filter.compact_non_reversible,
                &|side, grid| lookup(domain, side, grid),
            )
            .is_some_and(|(count, recipe)| {
                extracted_compacting_output(before, &bag.items, &recipe.result)
                    && compact_plan(
                        before,
                        slot,
                        count,
                        recipe,
                        |raw| craft.remainder(raw),
                        |a, b| domain.matches(&native, a, b),
                    )
                    .is_some_and(|plan| {
                        plan.apply_matching_admitted(
                            before,
                            |a, b| domain.matches(&native, a, b),
                            max,
                            |raw| domain.admits(raw),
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
    let lookup =
        |domain, side, grid: &[Vec<u8>]| compacting_recipes(craft, world, domain, side, grid);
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

#[cfg(test)]
mod registered_tests {
    use super::*;

    fn raw(id: &str, count: u32) -> Vec<u8> {
        with_amount(&crate::marker(id).unwrap(), count).unwrap()
    }

    fn recipe(id: &str, input: &str, count: u32, shaped: bool) -> crafting::RecipeMatch {
        crafting::RecipeMatch {
            result: raw(input, count),
            id: Some(id.to_owned()),
            serializer: if shaped {
                "minecraft:crafting_shaped".to_owned()
            } else {
                "minecraft:crafting_shapeless".to_owned()
            },
        }
    }

    fn native_choices(side: u8, grid: &[Vec<u8>]) -> Recipes {
        let all = |id: &str| {
            grid.len() == usize::from(side * side)
                && grid
                    .iter()
                    .all(|stack| item_id(stack).as_deref() == Some(id))
        };
        Some(if side == 3 && all("create:zinc_ingot") {
            vec![recipe(
                "create:zinc_block_from_compacting",
                "create:zinc_block",
                1,
                true,
            )]
        } else if side == 2 && all("create:cardboard") {
            vec![recipe(
                "create:cardboard_block",
                "create:cardboard_block",
                1,
                true,
            )]
        } else if side == 1 && all("create:zinc_block") {
            vec![recipe(
                "create:zinc_ingot_from_decompacting",
                "create:zinc_ingot",
                9,
                false,
            )]
        } else if side == 1 && all("create:cardboard_block") {
            vec![recipe(
                "create:cardboard_from_block",
                "create:cardboard",
                4,
                false,
            )]
        } else {
            Vec::new()
        })
    }

    fn definition(
        input: &[u8],
        advanced: bool,
        matches: &impl Fn(u8, &[Vec<u8>]) -> Recipes,
    ) -> Option<(u32, crafting::RecipeMatch)> {
        compacting_definition_with_shapes(
            input,
            advanced,
            true,
            matches,
            &CompactingShapes::default(),
        )
    }

    #[test]
    fn registered_domain_excludes_reserved_memory_and_nested_source() {
        let mut bag = Bag::new(0);
        assert!(registered_bag_admits(&bag));
        bag.settings.memory.insert(0, raw("create:zinc_ingot", 1));
        assert!(!registered_bag_admits(&bag));
        bag.settings.memory.clear();
        bag.items[0] = Some(raw("sophisticatedbackpacks:backpack", 1));
        assert!(!registered_bag_admits(&bag));
    }

    #[test]
    fn exact_registered_square_and_inverse_follow_upgrade_size() {
        let zinc = raw("create:zinc_ingot", 19);
        let cardboard = raw("create:cardboard", 9);
        assert!(definition(&zinc, false, &native_choices).is_none());
        let (count, zinc_block) = definition(&zinc, true, &native_choices).unwrap();
        assert_eq!(count, 9);
        assert_eq!(
            item_id(&zinc_block.result).as_deref(),
            Some("create:zinc_block")
        );
        let (count, cardboard_block) = definition(&cardboard, false, &native_choices).unwrap();
        assert_eq!(count, 4);
        assert_eq!(
            item_id(&cardboard_block.result).as_deref(),
            Some("create:cardboard_block")
        );
    }

    #[test]
    fn registered_choices_fail_closed_without_exact_unique_plain_inverse() {
        let zinc = raw("create:zinc_ingot", 19);
        let marked = crate::tank::set_field(&zinc, "CompactionMark", Value::Int(91)).unwrap();
        assert!(!plain_registered(&marked));
        assert!(definition(&marked, true, &native_choices).is_none());
        let ambiguous = |side, grid: &[Vec<u8>]| {
            let mut choices = native_choices(side, grid)?;
            if side == 3 && !choices.is_empty() {
                choices.push(recipe("test:other_forward", "create:brass_block", 1, true));
            }
            Some(choices)
        };
        let unavailable = |side, grid: &[Vec<u8>]| {
            if side == 3 {
                None
            } else {
                native_choices(side, grid)
            }
        };
        let wrong_inverse = |side, grid: &[Vec<u8>]| {
            if side == 1 && item_id(&grid[0]).as_deref() == Some("create:zinc_block") {
                Some(vec![recipe(
                    "test:wrong_inverse",
                    "create:zinc_ingot",
                    8,
                    false,
                )])
            } else {
                native_choices(side, grid)
            }
        };
        assert!(definition(&zinc, true, &ambiguous).is_none());
        assert!(definition(&zinc, true, &unavailable).is_none());
        assert!(definition(&zinc, true, &wrong_inverse).is_none());
        assert!(!plain_registered(&raw(
            "sophisticatedbackpacks:backpack",
            1
        )));
        assert!(!plain_registered(&raw(
            "sophisticatedbackpacks:compacting_upgrade",
            1
        )));
    }

    #[test]
    fn registered_plan_debits_exact_plain_resources_without_borrowing_marked_sample() {
        let input = raw("create:zinc_ingot", 4);
        let five = raw("create:zinc_ingot", 5);
        let marked = crate::tank::set_field(
            &raw("create:zinc_ingot", 9),
            "CompactionMark",
            Value::Int(91),
        )
        .unwrap();
        let items = vec![
            Some(input.clone()),
            Some(marked.clone()),
            Some(five.clone()),
        ];
        let (count, result) = definition(&input, true, &native_choices).unwrap();
        let plan = compact_plan(&items, 0, count, result, |_| None, same_item).unwrap();
        assert_eq!(plan.debits, vec![(0, 4), (2, 5)]);
        assert_eq!(plan.outputs.len(), 1);
        assert_eq!(
            item_id(&plan.outputs[0]).as_deref(),
            Some("create:zinc_block")
        );
        assert_eq!(
            items,
            vec![Some(input.clone()), Some(marked.clone()), Some(five)]
        );

        let (count, result) = definition(&input, true, &native_choices).unwrap();
        assert!(compact_plan(&items[..2], 0, count, result, |_| None, same_item).is_none());
        let (count, result) = definition(&input, true, &native_choices).unwrap();
        assert!(
            compact_plan(
                &items,
                0,
                count,
                result,
                |ingredient| (item_id(ingredient).as_deref() == Some("create:zinc_ingot"))
                    .then(|| raw("minecraft:bucket", 1)),
                same_item
            )
            .is_none()
        );
    }
}
