//! The portable component-bearing fluid from Create's PotionFluidHandler.
use std::collections::HashMap;

use fastnbt::Value;

use super::pipe_connection::FluidStack;
use crate::processing_recipes::item_id;

const FLUID: &str = "create:potion";
const CONTENTS: &str = "minecraft:potion_contents";
const BOTTLE_TYPE: &str = "create:potion_fluid_bottle_type";
const GLASS: &str = "minecraft:glass_bottle";
const BOTTLE_VOLUME: u32 = 250;

const BOTTLES: [(&str, &str); 3] = [
    ("regular", "minecraft:potion"),
    ("splash", "minecraft:splash_potion"),
    ("lingering", "minecraft:lingering_potion"),
];

fn field<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    match value {
        Value::Compound(fields) => fields.get(key),
        _ => None,
    }
}

fn stack(id: &str, contents: Option<Value>) -> Value {
    let mut fields = HashMap::from([
        ("id".to_owned(), Value::String(id.to_owned())),
        ("count".to_owned(), Value::Int(1)),
    ]);
    if let Some(contents) = contents {
        fields.insert(
            "components".into(),
            Value::Compound(HashMap::from([(CONTENTS.into(), contents)])),
        );
    }
    Value::Compound(fields)
}

pub(super) fn empty(item: &Value) -> Option<(FluidStack, Value)> {
    let id = item_id(item)?;
    let (kind, _) = BOTTLES.iter().find(|(_, bottle)| *bottle == id)?;
    let contents = field(item, "components").and_then(|fields| field(fields, CONTENTS));
    if contents.is_some_and(|contents| !matches!(contents, Value::Compound(_) | Value::String(_))) {
        return None;
    }
    Some((
        FluidStack {
            id: FLUID.into(),
            amount: BOTTLE_VOLUME,
            components: Some(Value::Compound(HashMap::from([
                (
                    CONTENTS.into(),
                    contents
                        .cloned()
                        .unwrap_or_else(|| Value::Compound(HashMap::new())),
                ),
                (BOTTLE_TYPE.into(), Value::String((*kind).to_owned())),
            ]))),
        },
        stack(GLASS, None),
    ))
}

pub(super) fn fill(id: &str, fluid: &FluidStack) -> Option<(u32, Value)> {
    if id != GLASS || fluid.id != FLUID {
        return None;
    }
    let components = fluid.components.as_ref()?;
    let kind = match field(components, BOTTLE_TYPE) {
        Some(Value::String(kind)) => kind.as_str(),
        None => "regular",
        _ => return None,
    };
    let (_, bottle) = BOTTLES.iter().find(|(name, _)| *name == kind)?;
    let contents = field(components, CONTENTS)?;
    if !matches!(contents, Value::Compound(_) | Value::String(_)) {
        return None;
    }
    Some((BOTTLE_VOLUME, stack(bottle, Some(contents.clone()))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn potion_containers_keep_complete_components_and_separate_bottle_types() {
        let contents = fastnbt::nbt!({"potion": 14, "custom_name": "witness",
            "custom_color": 34, "custom_effects": [{"id": "minecraft:speed", "duration": 120}]});
        let mut previous: Option<FluidStack> = None;
        for (_, bottle) in BOTTLES {
            let original = stack(bottle, Some(contents.clone()));
            let (fluid, container) = empty(&original).unwrap();
            assert_eq!(fluid.amount, BOTTLE_VOLUME);
            assert_eq!(item_id(&container), Some(GLASS));
            assert_eq!(fill(GLASS, &fluid), Some((BOTTLE_VOLUME, original)));
            assert!(fill("minecraft:bucket", &fluid).is_none());
            if let Some(previous) = previous {
                assert!(!previous.same_fluid_same_components(&fluid));
            }
            previous = Some(fluid);
        }
    }
}
