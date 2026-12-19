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

pub(crate) fn empty(item: &Value) -> Option<(FluidStack, Value)> {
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

// A brewing recipe can only round-trip the supported bottle and its potion
// contents. Never strip other item or fluid components to make a match.
pub(crate) fn brewing_input(fluid: &FluidStack) -> Option<Value> {
    if fluid.id == "minecraft:water"
        && fluid
            .components
            .as_ref()
            .is_none_or(|patch| matches!(patch, Value::Compound(fields) if fields.is_empty()))
    {
        return Some(stack(
            "minecraft:potion",
            Some(Value::Compound(HashMap::from([(
                "potion".into(),
                Value::String("minecraft:water".into()),
            )]))),
        ));
    }
    let Value::Compound(fields) = fluid.components.as_ref()? else {
        return None;
    };
    if fields.len() != 2 || !fields.contains_key(BOTTLE_TYPE) {
        return None;
    }
    fill(GLASS, fluid).map(|(_, bottle)| bottle)
}

pub(crate) fn is_plain_vanilla_brew(bottle: &Value) -> bool {
    matches!(
        field(bottle, "components").and_then(|components| field(components, CONTENTS)),
        Some(Value::Compound(contents)) if contents.len() == 1
            && matches!(contents.get("potion"), Some(Value::String(potion)) if potion.starts_with("minecraft:"))
    )
}

pub(crate) fn brewing_fluid(bottle: &Value) -> Option<FluidStack> {
    let Value::Compound(fields) = bottle else {
        return None;
    };
    if fields.len() != 3 || fields.get("count") != Some(&Value::Int(1)) {
        return None;
    }
    let Some(Value::Compound(components)) = fields.get("components") else {
        return None;
    };
    if components.len() != 1 {
        return None;
    }
    let contents = components.get(CONTENTS)?;
    if item_id(bottle) == Some("minecraft:potion")
        && matches!(contents, Value::Compound(fields) if fields.len() == 1
            && matches!(fields.get("potion"), Some(Value::String(potion)) if potion == "minecraft:water"))
    {
        return Some(FluidStack {
            id: "minecraft:water".into(),
            amount: BOTTLE_VOLUME,
            components: None,
        });
    }
    empty(bottle).map(|(fluid, _)| fluid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brewing_distinguishes_plain_vanilla_and_decorated_potions() {
        let water = FluidStack {
            id: "minecraft:water".into(),
            amount: 1_000,
            components: None,
        };
        let bottle = brewing_input(&water).unwrap();
        assert_eq!(item_id(&bottle), Some("minecraft:potion"));
        assert!(is_plain_vanilla_brew(&bottle));
        let decoded = brewing_fluid(&bottle).unwrap();
        assert!(decoded.same_fluid_same_components(&water));
        let splash = stack(
            "minecraft:splash_potion",
            Some(fastnbt::nbt!({"potion":"minecraft:water"})),
        );
        let splash_fluid = brewing_fluid(&splash).unwrap();
        assert_eq!(splash_fluid.id, FLUID);
        assert_eq!(brewing_input(&splash_fluid), Some(splash));
        let decorated = stack(
            "minecraft:potion",
            Some(fastnbt::nbt!({"potion":"minecraft:awkward","custom_name":"keep"})),
        );
        let (decorated_fluid, _) = empty(&decorated).unwrap();
        let round_trip = brewing_input(&decorated_fluid).unwrap();
        assert_eq!(round_trip, decorated);
        assert!(!is_plain_vanilla_brew(&round_trip));
        let extra = fastnbt::nbt!({
            "id": "minecraft:potion", "count": 1,
            "components": {"minecraft:potion_contents": {"custom_name":"owned"}, "minecraft:damage": 1},
        });
        assert!(brewing_fluid(&extra).is_none());
    }

    #[test]
    fn brewing_decorated_water_keeps_its_potion_components() {
        let decorated_water = stack(
            "minecraft:potion",
            Some(
                fastnbt::nbt!({"potion":"minecraft:water","custom_name":"keep","custom_color":5461356}),
            ),
        );
        let brewed_fluid = brewing_fluid(&decorated_water).unwrap();
        assert_eq!(brewed_fluid.id, FLUID);
        assert_eq!(
            fill(GLASS, &brewed_fluid),
            Some((BOTTLE_VOLUME, decorated_water))
        );
    }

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
