use moddedmc_api::{
    RegistrationError, Registry,
    services::machine_recipe_view::{MAX_ALTERNATIVES, MAX_RESULTS, typed as view},
};

use super::{BasinProcess, BoundBasinRow, Heat, RoutedBasinRecipe, guide_recipe_id, item_id};

fn visit(entry: &RoutedBasinRecipe, emit: &mut dyn FnMut(view::Recipe<'_>) -> bool) -> bool {
    let BoundBasinRow::Explicit(recipe) = &entry.recipe else {
        return true;
    };
    if (recipe.fluids.is_empty() && recipe.fluid_results.is_empty())
        || recipe.items.len() + recipe.fluids.len() > view::MAX_GROUPS
        || recipe.recipe.outputs.len() + recipe.fluid_results.len() > MAX_RESULTS
    {
        return true;
    }
    let sorted = |mut ids: Vec<_>| {
        ids.sort_unstable();
        ids
    };
    // The current guide cannot express stack-component gates. Do not show a
    // typed item row as though an unmarked item were an eligible ingredient.
    let Some(items) = recipe
        .items
        .iter()
        .map(|input| {
            input
                .ordinary_items()
                .map(|ids| ids.iter().map(String::as_str).collect::<Vec<_>>())
        })
        .collect::<Option<Vec<_>>>()
    else {
        return true;
    };
    let fluids = recipe
        .fluids
        .iter()
        .map(|fluid| sorted(fluid.plain_ids_at(fluid.amount).collect()))
        .collect::<Vec<_>>();
    if items
        .iter()
        .chain(&fluids)
        .any(|ids| !(1..=MAX_ALTERNATIVES).contains(&ids.len()))
    {
        return true;
    }
    let groups = items
        .iter()
        .map(|alternatives| view::Ingredient {
            unit: view::Unit::Item,
            amount: 1,
            alternatives,
        })
        .chain(
            fluids
                .iter()
                .zip(&recipe.fluids)
                .map(|(alternatives, fluid)| view::Ingredient {
                    unit: view::Unit::Millibucket,
                    amount: fluid.amount,
                    alternatives,
                }),
        )
        .collect::<Vec<_>>();
    let Some(mut products) = recipe
        .recipe
        .outputs
        .iter()
        .zip(&recipe.recipe.chances)
        .map(|(item, &chance)| {
            let fastnbt::Value::Compound(fields) = item else {
                return None;
            };
            let amount = u32::try_from(crate::belt_inventory::count(item)).ok()?;
            (!fields.contains_key("components") && amount > 0 && (0.0..=1.0).contains(&chance))
                .then(|| view::Product {
                    unit: view::Unit::Item,
                    amount,
                    id: item_id(item).unwrap_or_default(),
                    chance,
                })
                .filter(|product| !product.id.is_empty())
        })
        .collect::<Option<Vec<_>>>()
    else {
        return true;
    };
    for fluid in &recipe.fluid_results {
        if fluid.components.is_some() {
            return true;
        }
        products.push(view::Product {
            unit: view::Unit::Millibucket,
            amount: fluid.amount,
            id: &fluid.id,
            chance: 1.0,
        });
    }
    let Some(id) = guide_recipe_id(&recipe.id) else {
        return true;
    };
    emit(view::Recipe {
        id: &id,
        machine: match entry.process {
            BasinProcess::Mixing => "create:mixing",
            BasinProcess::Compacting => "create:compacting",
        },
        ticks: u32::try_from(recipe.recipe.duration).unwrap_or(0),
        heat: match recipe.minimum_heat {
            Heat::None => view::Heat::None,
            Heat::Heated => view::Heat::Heated,
            Heat::Superheated => view::Heat::Superheated,
            Heat::Cooled => view::Heat::Cooled,
            Heat::Frozen => view::Heat::Frozen,
        },
        groups: &groups,
        outputs: &products,
    })
}

struct Basin;
impl view::Catalogue for Basin {
    fn visit(emit: &mut dyn FnMut(view::Recipe<'_>) -> bool) -> bool {
        super::current().is_some_and(|book| book.basin.iter().all(|entry| visit(entry, emit)))
    }
}

pub(crate) fn publish(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    view::publish::<Basin>(registry, "create")
}
