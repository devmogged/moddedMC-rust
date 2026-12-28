use super::{
    Control, PER_PAGE, PROCESSING_TOGGLE_MODE, Pos, Role, Runtime, Stack, World, autocrafting,
    craft, decorated, processing, selected_matching_recipe, special, task,
};

fn resource_list<'s>(
    stacks: impl Iterator<Item = &'s Stack>,
) -> Vec<(autocrafting::Resource, u64)> {
    stacks
        .map(|stack| {
            (
                autocrafting::Resource::Item(stack.clone()),
                u64::from(stack.count),
            )
        })
        .collect::<task::List<_>>()
        .entries()
        .to_vec()
}

pub(super) fn pattern_layout(
    api: Runtime,
    world: World<'_>,
    pattern: &autocrafting::Installed,
) -> Option<task::Layout<autocrafting::Resource>> {
    match pattern {
        autocrafting::Installed::Crafting(pattern) => {
            let selected = selected_matching_recipe(api.crafting, world, &pattern.grid)?;
            if !pattern.matches(&selected) {
                return None;
            }
            let placement = pattern.grid.placement(api.crafting, world, &selected)?;
            let byproducts: Vec<_> = craft::Pattern::placement_remainders(&placement)?
                .into_iter()
                .flatten()
                .collect();
            let mut ingredients = Vec::new();
            for (index, slot) in pattern.grid.slots.iter().enumerate() {
                let Some(slot) = slot else { continue };
                let inputs = if pattern.grid.fuzzy
                    && matches!(
                        selected.serializer.as_str(),
                        "minecraft:crafting_shaped" | "minecraft:crafting_shapeless"
                    ) {
                    placement
                        .cells
                        .get(index)?
                        .alternatives
                        .iter()
                        .map(|id| Stack::of(id).map(autocrafting::Resource::Item))
                        .collect::<Option<Vec<_>>>()?
                } else {
                    // Special recipes have no placement ingredient metadata.
                    vec![autocrafting::Resource::Item(slot.clone())]
                };
                if inputs.is_empty() {
                    return None;
                }
                ingredients.push(task::Ingredient { amount: 1, inputs });
            }
            Some(task::Layout {
                ingredients,
                outputs: resource_list(std::iter::once(&pattern.result)),
                byproducts: resource_list(byproducts.iter()),
                external: false,
            })
        }
        autocrafting::Installed::Processing(pattern) => {
            // Item-fed machines can return fluid. Only reject a fluid supplier
            // with no paid input rather than silently dropping its layout.
            if pattern.inputs.iter().all(Option::is_none)
                && pattern
                    .outputs
                    .iter()
                    .flatten()
                    .any(|sample| matches!(sample, processing::Sample::Fluid { .. }))
            {
                return None;
            }
            Some(task::Layout {
                ingredients: pattern
                    .inputs
                    .iter()
                    .enumerate()
                    .filter_map(|(index, sample)| sample.as_ref().map(|sample| (index, sample)))
                    .map(|(index, sample)| {
                        let (key, amount) = sample.task_amount()?;
                        let inputs = match key {
                            autocrafting::Resource::Item(_) => pattern
                                .ingredient_inputs(index, api.tags)
                                .into_iter()
                                .map(autocrafting::Resource::Item)
                                .collect(),
                            key @ autocrafting::Resource::Fluid(_) => vec![key],
                        };
                        Some(task::Ingredient { amount, inputs })
                    })
                    .collect::<Option<Vec<_>>>()?,
                outputs: pattern
                    .outputs
                    .iter()
                    .flatten()
                    .map(processing::Sample::task_amount)
                    .collect::<Option<Vec<_>>>()?,
                byproducts: Vec::new(),
                external: true,
            })
        }
        // `PatternResolver` resolves both against the current recipes each time.
        autocrafting::Installed::Stonecutter(pattern) => {
            stonecutter_results(api, world, &pattern.input)?
                .iter()
                .any(|result| {
                    result.same_item(&pattern.output) && result.count == pattern.output.count
                })
                .then(|| single_layout([&pattern.input], &pattern.output))
        }
        autocrafting::Installed::SmithingTable(pattern) => {
            let [template, base, addition] = pattern.inputs();
            let result = api
                .crafting
                .smithing_result(world, &template.raw, &base.raw, &addition.raw)
                .and_then(|result| Stack::parse(&result))?;
            (result.same_item(&pattern.result) && result.count == pattern.result.count)
                .then(|| single_layout(pattern.inputs(), &pattern.result))
        }
    }
}

/// One of each input makes `output`, as the source's stonecutter and smithing
/// table patterns lay out.
fn single_layout<const N: usize>(
    inputs: [&Stack; N],
    output: &Stack,
) -> task::Layout<autocrafting::Resource> {
    task::Layout {
        ingredients: inputs
            .into_iter()
            .map(|input| task::Ingredient {
                amount: 1,
                inputs: vec![autocrafting::Resource::Item(input.clone())],
            })
            .collect(),
        outputs: resource_list(std::iter::once(output)),
        byproducts: Vec::new(),
        external: false,
    }
}

/// The Pattern Grid's `PatternType`: processing while the processing editor is on.
pub(super) fn pattern_type(world: World<'_>, site: Pos) -> Option<special::PatternType> {
    if processing::load_editor(world, site)?.enabled {
        return Some(special::PatternType::Processing);
    }
    Some(special::load(world, site)?.pattern_type)
}

/// `PatternTypeButton`: steps to the next type.
pub(super) fn cycle_pattern_type(world: World<'_>, site: Pos) -> bool {
    let Some(next) = pattern_type(world, site).map(special::PatternType::next) else {
        return false;
    };
    processing::update_editor(world, site, |editor| {
        editor.enabled = next == special::PatternType::Processing;
        Some(())
    })
    .is_some()
        && special::update(world, site, |editor| {
            editor.pattern_type = next;
            true
        })
}

/// Slot 48 shows the type the button switches to.
pub(super) fn pattern_type_button(
    current: special::PatternType,
    slots: &mut [Option<Vec<u8>>],
    controls: &mut Vec<Control>,
) {
    let next = current.next();
    slots[48] =
        Stack::of(next.icon()).and_then(|icon| decorated(&icon, Some(next.name()), &[], false));
    controls.push(Control {
        slot: 48,
        tag: PROCESSING_TOGGLE_MODE,
    });
}

/// Grid catalogue entries per page; the Pattern Grid's editors other than
/// crafting take the top two rows.
pub(super) fn per_page(role: Role, pattern_type: special::PatternType) -> usize {
    if pattern_type == special::PatternType::Processing {
        23
    } else if pattern_type != special::PatternType::Crafting {
        26
    } else if matches!(role, Role::CraftingGrid | Role::PatternGrid) {
        34
    } else {
        PER_PAGE
    }
}

/// The smithing table's result for the editor's three inputs.
pub(super) fn smithing_result(
    api: Runtime,
    world: World<'_>,
    inputs: &[Option<Stack>; special::SMITHING_SLOTS],
) -> Option<Stack> {
    let [Some(template), Some(base), Some(addition)] = inputs else {
        return None;
    };
    api.crafting
        .smithing_result(world, &template.raw, &base.raw, &addition.raw)
        .and_then(|result| Stack::parse(&result))
}

/// The stonecutter or smithing table pattern the editor would encode.
pub(super) fn special_pattern(
    api: Runtime,
    world: World<'_>,
    editor: &special::Editor,
) -> Option<autocrafting::Installed> {
    let pattern = match editor.pattern_type {
        special::PatternType::Stonecutter => {
            autocrafting::Installed::Stonecutter(special::StonecutterPattern {
                input: editor.stonecutter_input.clone()?,
                output: editor.stonecutter_output.clone()?,
            })
        }
        special::PatternType::SmithingTable => {
            let [Some(template), Some(base), Some(addition)] = editor.smithing.clone() else {
                return None;
            };
            autocrafting::Installed::SmithingTable(special::SmithingPattern {
                result: smithing_result(api, world, &editor.smithing)?,
                template,
                base,
                addition,
            })
        }
        special::PatternType::Crafting | special::PatternType::Processing => return None,
    };
    pattern_layout(api, world, &pattern).map(|_| pattern)
}

/// The stonecutter's results for one input, in recipe order.
pub(super) fn stonecutter_results(
    api: Runtime,
    world: World<'_>,
    input: &Stack,
) -> Option<Vec<Stack>> {
    Some(
        api.crafting
            .stonecutting_results(world, &input.raw, moddedmc_api::abi::MAX_CRAFTING_CHOICES)?
            .iter()
            .filter_map(|result| Stack::parse(result))
            .collect(),
    )
}
