//! Ordered native and registered external steps from Create's sequenced assembly recipes.

use super::{Json, ResultStack, is_registered_output, item_id, next_int, read_fluid_ingredient};
use crate::release_machine_recipes::recipe_input;
use fastnbt::Value;
use moddedmc_api::tags::Tags;
use moddedmc_processing_ingredients::RecipeInput;
use serde::Deserialize;
use std::collections::HashMap;

const COMPONENT: &str = "minecraft:custom_data";
const PROGRESS: &str = "create:sequenced_assembly";

const fn default_loops() -> i32 {
    1
}

#[derive(Deserialize)]
struct Definition {
    ingredient: Json,
    transitional_item: ResultStack,
    #[serde(default = "default_loops")]
    loops: i32,
    sequence: Vec<StepDefinition>,
    results: Vec<ResultStack>,
}

#[derive(Deserialize)]
struct StepDefinition {
    #[serde(rename = "type")]
    kind: String,
    ingredients: Vec<Json>,
    #[serde(default)]
    keep_held_item: bool,
    #[serde(default)]
    processing_time: i32,
    #[serde(flatten)]
    parameters: serde_json::Map<String, Json>,
}

pub(super) enum Step {
    Press,
    Cut {
        duration: i32,
        filter_output: Value,
    },
    External {
        kind: String,
        parameters: serde_json::Map<String, Json>,
    },
    Fill(moddedmc_processing_ingredients::SizedFluidInput),
    Deploying {
        held: RecipeInput,
        keep_held_item: bool,
    },
}

pub(super) struct Assembly {
    id: String,
    inputs: RecipeInput,
    intermediate: Transitional,
    steps: Vec<Step>,
    length: i32,
    results: Vec<(Value, f32)>,
    total_weight: f32,
}

impl Assembly {
    pub(super) fn parse(
        path: &str,
        bytes: &[u8],
        tags: &mut impl FnMut(&str) -> Vec<String>,
        tag_api: Tags,
    ) -> Option<Self> {
        let definition: Definition = serde_json::from_slice(bytes).ok()?;
        let (namespace, path) = path.split_once(":recipe/")?;
        let path = path.strip_suffix(".json")?;
        let inputs = recipe_input(&definition.ingredient, tags)?;
        let steps: Vec<_> = definition
            .sequence
            .into_iter()
            .map(
                |step| match (step.kind.as_str(), step.ingredients.as_slice()) {
                    ("create:pressing", [_]) => Some(Step::Press),
                    ("create:cutting", [_]) => Some(Step::Cut {
                        duration: step.processing_time,
                        // SawBlockEntity tests getResultItem (the recipe's
                        // declared first result), not the forced next result.
                        filter_output: serde_json::from_value::<ResultStack>(
                            step.parameters.get("results")?.as_array()?.first()?.clone(),
                        )
                        .ok()?
                        .into_processing_nbt()?,
                    }),
                    ("create:filling", [_, fluid]) => {
                        Some(Step::Fill(read_fluid_ingredient(fluid, tag_api)?))
                    }
                    ("create:deploying", [_, ingredient]) => {
                        let held = recipe_input(ingredient, tags)?;
                        (!held.is_empty()).then_some(Step::Deploying {
                            held,
                            keep_held_item: step.keep_held_item,
                        })
                    }
                    (kind, [_]) if crate::addon_assembly::declared(kind) => Some(Step::External {
                        kind: step.kind,
                        parameters: step.parameters,
                    }),
                    _ => None,
                },
            )
            .collect::<Option<_>>()?;
        let length = i32::try_from(steps.len())
            .ok()?
            .checked_mul(definition.loops)?;
        let stack = definition.transitional_item.into_nbt_with_components()?;
        if inputs.is_empty() || length <= 0 || !is_registered_output(&stack) {
            return None;
        }
        let intermediate = Transitional::new(stack)?;
        let results: Vec<_> = definition
            .results
            .into_iter()
            .filter(|item| item.chance > 0.0)
            .map(|item| {
                let weight = item.chance;
                let stack = item.into_processing_nbt().filter(is_registered_output)?;
                Some((stack, weight))
            })
            .collect::<Option<_>>()?;
        let total_weight: f32 = results.iter().map(|(_, weight)| weight).sum();
        if !total_weight.is_finite() || total_weight <= 0.0 {
            return None;
        }
        Some(Self {
            id: format!("{namespace}:{path}"),
            inputs,
            intermediate,
            steps,
            length,
            results,
            total_weight,
        })
    }

    pub(super) fn next(&self, item: &Value) -> Option<(&Step, Advance<'_>)> {
        let id = item_id(item)?;
        let step = match field(item, "components")
            .and_then(|item| field(item, COMPONENT))
            .and_then(|item| field(item, PROGRESS))
        {
            Some(progress) => {
                if !matches!(field(progress, "id"), Some(Value::String(id)) if id == &self.id)
                    || !matches!(self.intermediate.item.get("id"), Some(Value::String(key)) if key == id)
                {
                    return None;
                }
                let Value::Int(step) = field(progress, "step")? else {
                    return None;
                };
                *step
            }
            None if self
                .inputs
                .matches_stack(id, || fastnbt::to_bytes(item).ok()) =>
            {
                0
            }
            None => return None,
        };
        if !(0..self.length).contains(&step) {
            return None;
        }
        let stage = &self.steps[step as usize % self.steps.len()];
        Some((
            stage,
            Advance {
                assembly: self,
                step: step + 1,
            },
        ))
    }
}

fn field<'a>(value: &'a Value, name: &str) -> Option<&'a Value> {
    let Value::Compound(fields) = value else {
        return None;
    };
    fields.get(name)
}

pub struct Advance<'a> {
    assembly: &'a Assembly,
    step: i32,
}

impl Advance<'_> {
    pub(super) fn metadata(&self, parameters: &serde_json::Map<String, Json>) -> String {
        serde_json::json!({"id": self.assembly.id, "step": self.step, "parameters": parameters})
            .to_string()
    }

    pub(super) fn finish(&self) -> Value {
        let Self { assembly, step } = self;
        let step = *step;
        if step == assembly.length {
            let mut number = next_int(1 << 24) as f32 / (1 << 24) as f32 * assembly.total_weight;
            for (result, weight) in &assembly.results {
                number -= weight;
                if number < 0.0 {
                    return result.clone();
                }
            }
            return assembly.results.last().map_or_else(
                || Value::Compound(HashMap::new()),
                |(result, _)| result.clone(),
            );
        }
        assembly
            .intermediate
            .with_progress(Value::Compound(HashMap::from([
                ("id".to_owned(), Value::String(assembly.id.clone())),
                ("step".to_owned(), Value::Int(step)),
                (
                    "progress".to_owned(),
                    Value::Float(step as f32 / assembly.length as f32),
                ),
            ])))
    }
}

// The release copies the complete transition stack, then sets only its progress component.
// Stock clients carry this one mod component under custom_data.
struct Transitional {
    item: HashMap<String, Value>,
    components: HashMap<String, Value>,
    custom: HashMap<String, Value>,
}

impl Transitional {
    fn new(stack: Value) -> Option<Self> {
        let Value::Compound(mut item) = stack else {
            return None;
        };
        fn compound(value: Option<Value>) -> Option<HashMap<String, Value>> {
            match value {
                None => Some(HashMap::new()),
                Some(Value::Compound(fields)) => Some(fields),
                _ => None,
            }
        }
        item.insert("count".into(), Value::Int(1));
        let mut components = compound(item.remove("components"))?;
        components.remove("!minecraft:custom_data");
        let custom = compound(components.remove(COMPONENT))?;
        Some(Self {
            item,
            components,
            custom,
        })
    }

    fn with_progress(&self, value: Value) -> Value {
        let mut custom = self.custom.clone();
        custom.insert(PROGRESS.into(), value);
        let mut components = self.components.clone();
        components.insert(COMPONENT.into(), Value::Compound(custom));
        let mut item = self.item.clone();
        item.insert("components".into(), Value::Compound(components));
        Value::Compound(item)
    }
}
