//! The dictionary and inventory icon from Alex's Mobs 1.22.9.
use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    items::{self, Item},
};

const DICTIONARY: &str = "alexsmobs:animal_dictionary";

fn dictionary_defaults() -> Result<Vec<u8>, RegistrationError> {
    fastnbt::to_bytes(&super::MobNbt::from([
        ("id".into(), Value::String("minecraft:book".into())),
        (
            "components".into(),
            Value::Compound(super::MobNbt::from([(
                "minecraft:max_stack_size".into(),
                Value::Int(1),
            )])),
        ),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)
}

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    // shortcut: the original illustrated dictionary screen and mob-specific page
    // navigation require a companion client screen interface.
    items::require_defaults()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add_item(
            reg,
            &Item {
                id: DICTIONARY,
                display_name: "Animal Dictionary",
                carrier: "minecraft:book",
                model: "minecraft:item/book",
            },
            &dictionary_defaults()?,
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dictionary_is_unstackable_and_uses_source_recipe() {
        let nbt: super::super::MobNbt =
            fastnbt::from_bytes(&dictionary_defaults().unwrap()).unwrap();
        let Value::Compound(components) = &nbt["components"] else {
            panic!("components")
        };
        assert_eq!(components["minecraft:max_stack_size"], Value::Int(1));
        let recipe: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/alexsmobs/recipe/animal_dictionary.json"
        ))
        .unwrap();
        assert_eq!(
            recipe["ingredients"],
            serde_json::json!([
                {"item":"minecraft:book"}, {"tag":"alexsmobs:animal_dictionary_ingredient"}, {"tag":"c:dyes/green"}
            ])
        );
        assert_eq!(recipe["result"]["id"], DICTIONARY);
    }
}
