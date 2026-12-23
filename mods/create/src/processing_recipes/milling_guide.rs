use moddedmc_api::{
    RegistrationError, Registry,
    services::machine_recipe_view::{self as view, Catalogue, Product},
};
use moddedmc_processing_ingredients::RecipeInput;

use super::{Recipe, item_id};

pub(super) struct MillingRow {
    id: String,
    ticks: u32,
    inputs: Vec<String>,
    outputs: Vec<(String, u16, f32)>,
}

impl MillingRow {
    pub(super) fn from_recipe(path: &str, input: &RecipeInput, recipe: &Recipe) -> Option<Self> {
        let (namespace, path) = path.split_once(":recipe/")?;
        let id = format!("{namespace}:{}", path.strip_suffix(".json")?);
        let inputs = input.ordinary_items()?;
        if !(1..=view::MAX_ALTERNATIVES).contains(&inputs.len())
            || !(1..=view::MAX_RESULTS).contains(&recipe.outputs.len())
        {
            return None;
        }
        let outputs = recipe
            .outputs
            .iter()
            .zip(&recipe.chances)
            .map(|(value, &chance)| {
                let fastnbt::Value::Compound(nbt) = value else {
                    return None;
                };
                if nbt.contains_key("components") || !(0.0..=1.0).contains(&chance) {
                    return None;
                }
                let count = u16::try_from(crate::belt_inventory::count(value)).ok()?;
                (count != 0).then_some((item_id(value)?.to_owned(), count, chance))
            })
            .collect::<Option<_>>()?;
        Some(Self {
            id,
            ticks: u32::try_from(recipe.duration).ok()?,
            inputs: inputs.to_vec(),
            outputs,
        })
    }

    fn visit(&self, emit: &mut dyn FnMut(view::Recipe<'_>) -> bool) -> bool {
        let inputs = self.inputs.iter().map(String::as_str).collect::<Vec<_>>();
        let outputs = self
            .outputs
            .iter()
            .map(|(item, count, chance)| Product {
                item,
                count: *count,
                chance: *chance,
            })
            .collect::<Vec<_>>();
        emit(view::Recipe {
            id: &self.id,
            machine: "create:milling",
            ticks: self.ticks,
            inputs: &inputs,
            outputs: &outputs,
        })
    }
}

struct Milling;
impl Catalogue for Milling {
    fn visit(emit: &mut dyn FnMut(view::Recipe<'_>) -> bool) -> bool {
        super::current()
            .is_some_and(|book| book.milling_guide.iter().all(|recipe| recipe.visit(emit)))
    }
}

/// The optional guide observes the same immutable recipe generation as the Millstone.
pub(crate) fn publish(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    view::publish::<Milling>(registry, "create")
}
