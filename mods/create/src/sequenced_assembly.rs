//! Ordered native and registered external steps from Create's sequenced assembly recipes.

use super::{
    Json, ResultStack, is_registered_output, item_id, next_int, read_fluid_ingredient,
    read_ingredient,
};
use fastnbt::Value;
use moddedmc_api::tags::Tags;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};

const COMPONENT: &str = "minecraft:custom_data";
const PROGRESS: &str = "create:sequenced_assembly";

#[derive(Deserialize)]
struct Definition {
    ingredient: Json,
    transitional_item: ResultStack,
    #[serde(default = "super::one")]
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

impl StepDefinition {
    fn external_recipe(self) -> Json {
        let mut recipe = self.parameters;
        recipe.insert("type".into(), Json::String(self.kind));
        recipe.insert("ingredients".into(), Json::Array(self.ingredients));
        if self.keep_held_item {
            recipe.insert("keep_held_item".into(), Json::Bool(true));
        }
        if self.processing_time != 0 {
            recipe.insert("processing_time".into(), Json::from(self.processing_time));
        }
        Json::Object(recipe)
    }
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
    ExternalRecipe {
        kind: String,
        recipe: Json,
    },
    Fill {
        fluids: HashSet<String>,
        amount: u32,
    },
    Deploying {
        held: HashSet<String>,
        keep_held_item: bool,
    },
}

pub(super) struct Assembly {
    id: String,
    inputs: HashSet<String>,
    intermediate: Value,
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
        let mut inputs = HashSet::new();
        read_ingredient(&definition.ingredient, tags, &mut inputs);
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
                        .into_nbt()?,
                    }),
                    ("create:filling", [_, fluid]) => {
                        let (fluids, amount) = read_fluid_ingredient(fluid, tag_api)?;
                        Some(Step::Fill { fluids, amount })
                    }
                    ("create:deploying", [_, ingredient]) => {
                        let mut held = HashSet::new();
                        read_ingredient(ingredient, tags, &mut held);
                        (!held.is_empty()).then_some(Step::Deploying {
                            held,
                            keep_held_item: step.keep_held_item,
                        })
                    }
                    (kind, [_, ..]) if crate::addon_assembly::declared_recipe(kind) => {
                        Some(Step::ExternalRecipe { kind: kind.into(), recipe: step.external_recipe() })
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
        let intermediate = definition.transitional_item.into_nbt()?;
        if inputs.is_empty() || length <= 0 || !is_registered_output(&intermediate) {
            return None;
        }
        let results: Vec<_> = definition
            .results
            .into_iter()
            .filter(|item| item.chance > 0.0)
            .map(|item| {
                let weight = item.chance;
                let stack = item.into_nbt().filter(is_registered_output)?;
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
                    || item_id(&self.intermediate) != Some(id)
                {
                    return None;
                }
                let Value::Int(step) = field(progress, "step")? else {
                    return None;
                };
                *step
            }
            None if self.inputs.contains(id) => 0,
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

    pub(super) fn external_candidate(&self, recipe: &Json, generation: u64) -> String {
        serde_json::json!({
            "id": self.assembly.id,
            "step": self.step,
            "generation": generation,
            "recipe": recipe,
        }).to_string()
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
        let mut item = assembly.intermediate.clone();
        if let Value::Compound(fields) = &mut item {
            fields.insert("count".to_owned(), Value::Int(1));
            let progress = Value::Compound(HashMap::from([
                ("id".to_owned(), Value::String(assembly.id.clone())),
                ("step".to_owned(), Value::Int(step)),
                (
                    "progress".to_owned(),
                    Value::Float(step as f32 / assembly.length as f32),
                ),
            ]));
            let custom = Value::Compound(HashMap::from([(PROGRESS.to_owned(), progress)]));
            fields.insert(
                "components".to_owned(),
                Value::Compound(HashMap::from([(COMPONENT.to_owned(), custom)])),
            );
        }
        item
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stack(id: &str, count: i32) -> Value {
        Value::Compound(HashMap::from([
            ("id".into(), Value::String(id.into())),
            ("count".into(), Value::Int(count)),
        ]))
    }

    #[test]
    fn external_and_cutting_share_exact_progress_and_final_result() {
        let intermediate = stack("test:incomplete_wire", 1);
        let assembly = Assembly {
            id: "test:wire".into(),
            inputs: HashSet::from(["test:diamond".into()]),
            intermediate: intermediate.clone(),
            steps: vec![
                Step::Cut {
                    duration: 0,
                    filter_output: intermediate.clone(),
                },
                Step::External {
                    kind: "test:energising".into(),
                    parameters: serde_json::Map::from_iter([(
                        "energy_needed".into(),
                        Json::from(100),
                    )]),
                },
            ],
            length: 6,
            results: vec![(stack("test:wire", 2), 1.0)],
            total_weight: 1.0,
        };
        assert!(assembly.next(&intermediate).is_none());
        let mut input = stack("test:diamond", 1);
        for step in 1..=6 {
            let (stage, advance) = assembly.next(&input).unwrap();
            if step % 2 == 1 {
                assert!(matches!(stage, Step::Cut { duration: 0, .. }));
            } else {
                let Step::External { kind, parameters } = stage else {
                    panic!("wrong stage")
                };
                assert_eq!(kind, "test:energising");
                let metadata: Json = serde_json::from_str(&advance.metadata(parameters)).unwrap();
                assert_eq!(metadata["id"], "test:wire");
                assert_eq!(metadata["step"], step);
                assert_eq!(metadata["parameters"]["energy_needed"], 100);
            }
            input = advance.finish();
            if step < 6 {
                assert_eq!(item_id(&input), Some("test:incomplete_wire"));
                let progress = field(&input, "components")
                    .and_then(|v| field(v, COMPONENT))
                    .and_then(|v| field(v, PROGRESS))
                    .unwrap();
                assert_eq!(field(progress, "step"), Some(&Value::Int(step)));
                // Round trip the actual saved NBT before the next lookup.
                input = fastnbt::from_bytes(&fastnbt::to_bytes(&input).unwrap()).unwrap();
            }
        }
        assert_eq!(input, stack("test:wire", 2));
        assert!(assembly.next(&input).is_none());
    }
}
