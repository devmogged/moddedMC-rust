//! Create Enchantment Industry 2.5.4 (Fabric, Minecraft 1.20.1).
//! Item registration. Machine processing is implemented separately.

use std::{collections::HashMap, sync::OnceLock};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    content::{self, Content},
    interaction::{self, Interaction, InteractionExtension},
    items::{self, Item, ItemDefaults, Items},
    mobs::{self, Mobs},
};

const ITEMS: [(&str, &str, &str, &str); 2] = [
    (
        "create_enchantment_industry:blazes_enchanting_handbook",
        "Blaze's Enchanting Handbook",
        "minecraft:book",
        "create_enchantment_industry:item/blazes_enchanting_handbook",
    ),
    (
        "create_enchantment_industry:experience_cake_base",
        "Cake Base o' Enchanting",
        "minecraft:paper",
        "create_enchantment_industry:item/experience_cake_base",
    ),
];

static ITEMS_API: OnceLock<Items> = OnceLock::new();
static DEFAULTS: OnceLock<ItemDefaults> = OnceLock::new();
static CONTENT: OnceLock<Content> = OnceLock::new();
static INTERACTION: OnceLock<Interaction> = OnceLock::new();
static MOBS: OnceLock<Mobs> = OnceLock::new();

const FOIL_ITEMS: [(&str, &str); 3] = [
    ("experience_cake", "Cake o' Enchanting"),
    ("experience_cake_slice", "Cake Slice o' Enchanting"),
    ("super_experience_nugget", "Nugget of Super Experience"),
];

const TEMPLATES: [(&str, &str); 2] = [
    ("enchanting_template", "Enchanting Template"),
    ("super_enchanting_template", "Super Enchanting Template"),
];

// The Fabric jar gives both templates the same rarity as its foil items,
// but EnchantingTemplateItem only glints when stored enchantments are present.
fn template_defaults() -> Result<Vec<u8>, RegistrationError> {
    fastnbt::to_bytes(&Value::Compound(HashMap::from([
        ("id".into(), Value::String("minecraft:paper".into())),
        ("count".into(), Value::Int(1)),
        (
            "components".into(),
            Value::Compound(HashMap::from([(
                "minecraft:rarity".into(),
                Value::String("rare".into()),
            )])),
        ),
    ])))
    .map_err(|_| RegistrationError::InvalidDefinition)
}

// Both released FoilItem entries are ordinary, non-food items with rare rarity
// and unconditional glint (FoilItem.isFoil returns true).
fn foil_defaults() -> Result<Vec<u8>, RegistrationError> {
    fastnbt::to_bytes(&Value::Compound(HashMap::from([
        ("id".into(), Value::String("minecraft:paper".into())),
        ("count".into(), Value::Int(1)),
        (
            "components".into(),
            Value::Compound(HashMap::from([
                ("minecraft:rarity".into(), Value::String("rare".into())),
                (
                    "minecraft:enchantment_glint_override".into(),
                    Value::Byte(1),
                ),
            ])),
        ),
    ])))
    .map_err(|_| RegistrationError::InvalidDefinition)
}

pub struct EnchantmentIndustry;

impl Mod for EnchantmentIndustry {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        // ItemUse borrows the player through the SDK's per-mod entity table.
        moddedmc_api::entities::require()?
            .require_extension(moddedmc_api::entities::EntitiesExtension::Movement)?;
        moddedmc_api::entities::require()?
            .require_extension(moddedmc_api::entities::EntitiesExtension::Damage)?;
        moddedmc_api::entities::require()?
            .require_extension(moddedmc_api::entities::EntitiesExtension::PlayerFlight)?;
        crate::hand_polishing::require()?;
        moddedmc_api::entities::require()?
            .require_extension(moddedmc_api::entities::EntitiesExtension::PlayerInventory)?;
        moddedmc_api::entities::require()?
            .require_extension(moddedmc_api::entities::EntitiesExtension::Player)?;
        moddedmc_api::entities::require()?
            .require_extension(moddedmc_api::entities::EntitiesExtension::MayBuild)?;
        crate::effective_enchantments::require()?;
        crate::data_maps::require()?;
        crate::modern_registry::require()?;
        crate::processing_config::load();
        crate::disenchant::require()?;
        crate::advancements::require()?;
        let _ = ITEMS_API.set(items::require()?);
        let _ = DEFAULTS.set(items::require_defaults()?);
        let content = content::require()?;
        content.require_block_material()?;
        crate::grindstone_machine::require(content)?;
        crate::experience_hatch::require(content)?;
        crate::experience_lantern::require(content)?;
        crate::printer::require(content)?;
        crate::blaze_fuel::require(content)?;
        crate::lightning_charge::require(content)?;
        let _ = CONTENT.set(content);
        let interaction = interaction::require()?;
        interaction.require_extension(InteractionExtension::ItemUse)?;
        interaction.require_extension(InteractionExtension::BlockUse)?;
        interaction.require_extension(InteractionExtension::PlayerPlaced)?;
        let _ = INTERACTION.set(interaction);
        let _ = MOBS.set(mobs::require()?);
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let items = ITEMS_API
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?;
        for &(id, display_name, carrier, model) in &ITEMS {
            items.add_item(
                registry,
                &Item {
                    id,
                    display_name,
                    carrier,
                    model,
                },
            )?;
        }
        let defaults = DEFAULTS.get().ok_or(RegistrationError::InvalidDefinition)?;
        let nbt = foil_defaults()?;
        for (name, display_name) in FOIL_ITEMS {
            defaults.add_item(
                registry,
                &Item {
                    id: &format!("create_enchantment_industry:{name}"),
                    display_name,
                    carrier: "minecraft:paper",
                    model: &format!("create_enchantment_industry:item/{name}"),
                },
                &nbt,
            )?;
        }
        let nbt = template_defaults()?;
        for (name, display_name) in TEMPLATES {
            defaults.add_item(
                registry,
                &Item {
                    id: &format!("create_enchantment_industry:{name}"),
                    display_name,
                    carrier: "minecraft:paper",
                    model: &format!("create_enchantment_industry:item/{name}"),
                },
                &nbt,
            )?;
        }
        crate::experience_materials::register(
            *CONTENT.get().ok_or(RegistrationError::InvalidDefinition)?,
            registry,
        )?;
        crate::grindstone_machine::register(
            *CONTENT.get().ok_or(RegistrationError::InvalidDefinition)?,
            registry,
        )?;
        crate::experience_hatch::register(
            *CONTENT.get().ok_or(RegistrationError::InvalidDefinition)?,
            registry,
        )?;
        crate::experience_lantern::register(
            *CONTENT.get().ok_or(RegistrationError::InvalidDefinition)?,
            registry,
        )?;
        crate::printer::register(
            *CONTENT.get().ok_or(RegistrationError::InvalidDefinition)?,
            registry,
        )?;
        crate::blaze_fuel::register(
            *CONTENT.get().ok_or(RegistrationError::InvalidDefinition)?,
            registry,
        )?;
        crate::lightning_charge::register(registry)?;
        crate::advancements::register(registry)?;
        INTERACTION
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .on_player_placed(registry, crate::advancements::placed)?;
        INTERACTION
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .on_item_use(registry, item_use)?;
        INTERACTION
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .on_use_on_block(registry, crate::grindstone_machine::use_on_block)?;
        INTERACTION
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .on_use_block(registry, use_block)?;
        Ok(())
    }

    fn menu_click(&self, player: moddedmc_api::Player<'_>, action: &str) {
        crate::hatch_controls::click(&player, action);
        crate::blaze_enchanting::click(&player, action);
        crate::blaze_forger::click(&player, action);
    }
}

fn use_block(context: &mut interaction::UseBlock<'_>) -> interaction::BlockUseResult {
    let result = crate::blaze_fuel::use_block(context);
    if !matches!(result, interaction::BlockUseResult::Pass) {
        return result;
    }
    let result = crate::printer::use_block(context);
    if !matches!(result, interaction::BlockUseResult::Pass) {
        return result;
    }
    match crate::experience_hatch::use_block(context) {
        interaction::BlockUseResult::Pass => crate::grindstone_machine::use_block(context),
        result => result,
    }
}

fn item_use(context: &mut interaction::ItemUse<'_>) -> interaction::ItemUseResult {
    crate::experience_materials::use_item(context, MOBS.get().copied())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_entries_are_the_published_plain_items() {
        assert_eq!(
            ITEMS.map(|(id, _, _, _)| id),
            [
                "create_enchantment_industry:blazes_enchanting_handbook",
                "create_enchantment_industry:experience_cake_base",
            ]
        );
        assert_ne!(ITEMS[0].2, ITEMS[1].2);
    }

    #[test]
    fn foil_items_have_rare_glint_and_no_food_components() {
        let Value::Compound(stack) = fastnbt::from_bytes(&foil_defaults().unwrap()).unwrap() else {
            panic!("expected saved stack");
        };
        let Value::Compound(components) = &stack["components"] else {
            panic!("expected components");
        };
        assert_eq!(components.len(), 2);
        assert_eq!(components["minecraft:rarity"], Value::String("rare".into()));
        assert_eq!(
            components["minecraft:enchantment_glint_override"],
            Value::Byte(1)
        );
    }
}
