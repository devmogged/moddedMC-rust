use std::collections::{BTreeMap, BTreeSet};

use super::super::IngredientRef;
use moddedmc_api::{crafting::CookingKind, services::machine_recipe_view as catalogue};
use pumpkin_core::{server::Server, server::recipe::DynamicRecipe};
use pumpkin_data::{
    item::Item,
    recipes::{CookingRecipeKind, CookingRecipeType, RECIPES_COOKING},
};
use pumpkin_protocol::codec::recipe::OwnedCookingRecipeType;

use super::{Entry, Group, Measured, Product, Rows, add};

pub(super) struct Profile {
    machine: String,
    kind: CookingRecipeKind,
    scale: f32,
    min: u32,
}

impl From<catalogue::typed::Cooking<'_>> for Profile {
    fn from(row: catalogue::typed::Cooking<'_>) -> Self {
        Self {
            machine: row.machine.into(),
            kind: match row.kind {
                CookingKind::Blasting => CookingRecipeKind::Blasting,
                CookingKind::Smelting => CookingRecipeKind::Smelting,
                CookingKind::Smoking => CookingRecipeKind::Smoking,
            },
            scale: f32::from(row.numerator) / f32::from(row.denominator),
            min: u32::from(row.minimum_ticks),
        }
    }
}

impl Profile {
    const fn label(&self) -> &'static str {
        match self.kind {
            CookingRecipeKind::Blasting => "Blasting",
            CookingRecipeKind::Smelting => "Smelting",
            CookingRecipeKind::Smoking => "Smoking",
            CookingRecipeKind::CampfireCooking => "Campfire cooking",
        }
    }

    fn ingredients(&self, server: &Server) -> BTreeSet<String> {
        // Enumerate only the current recipe family's candidate holders, not every item.
        let dynamic = server.recipe_manager.get_dynamic_recipes_internal();
        let blocked = server.recipe_manager.blocked_vanilla_recipes();
        let native = RECIPES_COOKING.iter().filter_map(|row| {
            let ((CookingRecipeType::Smelting(row), CookingRecipeKind::Smelting)
            | (CookingRecipeType::Blasting(row), CookingRecipeKind::Blasting)
            | (CookingRecipeType::Smoking(row), CookingRecipeKind::Smoking)) = (row, &self.kind)
            else {
                return None;
            };
            (!blocked
                .as_ref()
                .is_some_and(|ids| ids.contains(row.recipe_id)))
            .then_some(IngredientRef::Vanilla(&row.ingredient))
        });
        let dynamic = dynamic.iter().filter_map(|row| {
            let DynamicRecipe::Cooking(row) = row else {
                return None;
            };
            let ((OwnedCookingRecipeType::Smelting(row), CookingRecipeKind::Smelting)
            | (OwnedCookingRecipeType::Blasting(row), CookingRecipeKind::Blasting)
            | (OwnedCookingRecipeType::Smoking(row), CookingRecipeKind::Smoking)) =
                (row, &self.kind)
            else {
                return None;
            };
            Some(IngredientRef::Dynamic(&row.ingredient))
        });
        native
            .chain(dynamic)
            .flat_map(|ingredient| {
                crate::crafting::alternatives(ingredient, Some(&server.datapack_manager))
            })
            .collect()
    }

    pub(super) fn add(&self, server: &Server, rows: &mut Rows) -> bool {
        let mut by_recipe = BTreeMap::<_, Vec<_>>::new();
        for name in self.ingredients(server) {
            // The machine uses this native first match too; do not show shadowed inputs.
            let Some(item) = Item::from_registry_key(&name) else {
                continue;
            };
            let Some(choice) = server
                .recipe_manager
                .cooking_choices(item, &self.kind, 1)
                .pop()
            else {
                continue;
            };
            if choice.count == 0 || choice.ticks <= 0 {
                continue;
            }
            let ticks = ((choice.ticks as f32 * self.scale).ceil() as u32).max(self.min);
            by_recipe
                .entry((
                    choice.id,
                    choice.result.identifier().into_owned(),
                    choice.count,
                    ticks,
                ))
                .or_default()
                .push(name);
        }
        by_recipe
            .into_iter()
            .all(|((id, output, count, ticks), alternatives)| {
                if alternatives.len() > catalogue::MAX_ALTERNATIVES {
                    return true;
                }
                add(
                    rows,
                    Entry {
                        id: id.into_owned(),
                        machine: self.machine.clone(),
                        ticks,
                        inputs: Vec::new(),
                        outputs: Vec::new(),
                        measured: Some(Measured {
                            heat: "None",
                            cooking: Some(self.label()),
                            groups: vec![Group {
                                unit: "item",
                                amount: 1,
                                alternatives,
                            }],
                            products: vec![Product {
                                id: output,
                                unit: "item",
                                amount: u32::from(count),
                                chance: 1.0,
                            }],
                        }),
                    },
                )
            })
    }
}
