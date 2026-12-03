//! The dictionary and inventory icon from Alex's Mobs 1.22.9.
use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    items::{self, Item},
};

const DICTIONARY: &str = "alexsmobs:animal_dictionary";
const TAB_ICON: &str = "alexsmobs:tab_icon";

fn tab_icon() -> Item<'static> {
    Item {
        id: TAB_ICON,
        display_name: "Alex's Mobs",
        carrier: "minecraft:paper",
        model: "minecraft:item/paper",
    }
}

fn dictionary_defaults() -> Result<Vec<u8>, RegistrationError> {
    fastnbt::to_bytes(&super::MobNbt::from([
        ("id".into(), Value::String("minecraft:book".into())),
        (
            "components".into(),
            Value::Compound(super::MobNbt::from([
                ("minecraft:max_stack_size".into(), Value::Int(1)),
                (
                    "minecraft:lore".into(),
                    Value::List(vec![Value::String("By Professor Alex Khaan".into())]),
                ),
            ])),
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
        )?;
    // shortcut: the renderer-only icon and exclusion from the creative
    // inventory need companion rendering and creative-tab registration support.
    items::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add_item(reg, &tab_icon())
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
        assert_eq!(
            components["minecraft:lore"],
            Value::List(vec![Value::String("By Professor Alex Khaan".into())])
        );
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

    #[test]
    fn tab_icon_keeps_its_inventory_item_identity() {
        let icon = tab_icon();
        assert_eq!(icon.id, "alexsmobs:tab_icon");
        assert_eq!(icon.display_name, "Alex's Mobs");
    }
}
