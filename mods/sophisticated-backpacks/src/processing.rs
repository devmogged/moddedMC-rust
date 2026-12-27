//! Source-backed portable processing. A proposal never mutates a physical
//! player slot; all debits, results and remainders must fit one saved bag.
use super::*;
use moddedmc_api::stacks::{self, ItemStacks};

pub const PAGE: u8 = 7;
pub const CRAFT_CHOICES: u8 = 8;
pub const STONE_CHOICES: u8 = 9;
pub const CHOICE_TAG: u64 = 200;
pub fn is_choice_page(page: u8) -> bool {
    matches!(page, CRAFT_CHOICES | STONE_CHOICES)
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Choice {
    pub result: Vec<u8>,
    id: Option<String>,
    serializer: String,
}

pub fn choices(world: World<'_>, bag: &Bag, page: u8) -> Option<Vec<Choice>> {
    let craft = crafting::require().ok()?;
    if page == CRAFT_CHOICES && Operation::Craft.enabled(bag) {
        let grid = bag
            .items
            .get(..9)?
            .iter()
            .map(|stack| match stack {
                Some(raw) if safe_stack(raw) => with_amount(raw, 1),
                None => Some(Vec::new()),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()?;
        let matches = craft.enumerate_recipes(world, 3, 3, &grid, 45)?.matches;
        Some(
            matches
                .into_iter()
                .filter(ordinary_recipe)
                .map(|recipe| Choice {
                    result: recipe.result,
                    id: recipe.id,
                    serializer: recipe.serializer,
                })
                .collect(),
        )
    } else if page == STONE_CHOICES && Operation::Stonecut.enabled(bag) {
        let input = bag
            .items
            .first()?
            .as_deref()
            .filter(|raw| safe_stack(raw))?;
        Some(
            craft
                .stonecutting_results(world, &with_amount(input, 1)?, 45)?
                .into_iter()
                .filter(|raw| safe_stack(raw))
                .map(|result| Choice {
                    result,
                    id: None,
                    serializer: "minecraft:stonecutting".into(),
                })
                .collect(),
        )
    } else {
        None
    }
}

pub fn execute_choice(
    world: World<'_>,
    bag: &mut Bag,
    page: u8,
    expected: &[Stack],
    choice: &Choice,
) -> Result<(), &'static str> {
    let op = if page == CRAFT_CHOICES {
        Operation::Craft
    } else {
        Operation::Stonecut
    };
    validate_operation(bag, op, expected)?;
    let current = choices(world, bag, page).ok_or("Recipe choices unavailable.")?;
    if !current.iter().any(|candidate| {
        candidate.id == choice.id
            && candidate.serializer == choice.serializer
            && same_stack(
                &Some(candidate.result.clone()),
                &Some(choice.result.clone()),
            )
    }) {
        return Err("Selected recipe changed. Open the recipe list again.");
    }
    let craft = crafting::require().map_err(|_| "Native recipe service unavailable.")?;
    let stacks = stacks::require().map_err(|_| "Native stack service unavailable.")?;
    let plan = if page == CRAFT_CHOICES {
        craft_plan(
            &bag.items,
            |_| {
                Some(crafting::RecipeMatch {
                    id: choice.id.clone(),
                    serializer: choice.serializer.clone(),
                    result: choice.result.clone(),
                })
            },
            |raw| craft.remainder(raw),
        )
    } else {
        Some(Plan {
            debits: vec![(0, 1)],
            outputs: vec![choice.result.clone()],
        })
    }
    .ok_or("Selected recipe is unavailable.")?;
    bag.items = plan
        .apply(&bag.items, |raw| stacks.info(raw).map(|i| i.max_count))
        .ok_or("Processing output or remainder does not fit.")?;
    Ok(())
}
pub const CRAFT: u64 = 91;
pub const STONECUT: u64 = 92;
pub const SMITH: u64 = 93;
pub const VOID_FILTER: u64 = 94;
pub const ANVIL: u64 = 95;
pub const COOK: u64 = 96;
pub const ANVIL_FIRST_PAGE: u8 = 84;
pub const ANVIL_OPEN: u64 = 420;
pub const ANVIL_TAKE: u64 = 427;
pub const RECIPE_SHIFT: u64 = 1_060;
const SHIFT_STORAGE: &str = "sophisticatedcore:shift_click_into_storage";
pub const CRAFT_FIRST_PAGE: u8 = 97;
pub const CRAFT_OPEN: u64 = 440;
pub const CRAFT_TAKE: u64 = 447;
pub const CRAFT_REFILL: u64 = 448;
pub const CRAFT_NEXT: u64 = 449;
pub const GRID_SLOTS: [usize; 9] = [0, 1, 2, 9, 10, 11, 18, 19, 20];
const CRAFT_DATA: &str = "sophisticatedbackpacks:crafting";

pub fn craft_index(page: u8) -> Option<usize> {
    page.checked_sub(CRAFT_FIRST_PAGE)
        .filter(|&i| i < MAX_UPGRADES)
        .map(usize::from)
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct CraftGrid {
    pub slots: [Stack; 9],
    #[serde(default)]
    pub refill: bool,
    #[serde(default)]
    selected: Option<Choice>,
}

// Only the interactive matrix resolves the exact selected recipe, including
// its finisher and per-cell remainders. Accept ordinary player-authored item
// components here, never mod remainders with opaque state or archive carriers.
// Other processors stay vanilla-only.
pub(super) fn grid_stack(raw: &[u8]) -> bool {
    let Some(fields) = stack_fields(raw) else {
        return false;
    };
    let Some(Value::String(id)) = fields.get("id") else {
        return false;
    };
    if id.starts_with("minecraft:") {
        return workstation_vanilla_stack(raw);
    }
    if crate::release_crafting_materials::contains(id)
        && simple_material_annotations(&fields)
        && station_recipe_stack(raw)
    {
        return true;
    }
    id.contains(':')
        && tier(id).is_none()
        && !id.ends_with("shulker_box")
        && !id.ends_with("bundle")
        && fields
            .keys()
            .all(|k| matches!(k.as_str(), "id" | "count" | "components"))
        && fields.get("components").is_none_or(|patch| {
            matches!(patch, Value::Compound(parts) if parts.keys().all(|key| matches!(
                key.as_str(),
                "minecraft:custom_name"
                    | "minecraft:item_name"
                    | "minecraft:lore"
                    | "minecraft:damage"
                    | "minecraft:repair_cost"
                    | "minecraft:enchantments"
                    | "minecraft:stored_enchantments"
                    | "minecraft:unbreakable"
                    | "minecraft:dyed_color"
                    | "minecraft:trim"
            )))
        })
}

fn simple_material_annotations(fields: &HashMap<String, Value>) -> bool {
    let Some(Value::Compound(components)) = fields.get("components") else {
        return false;
    };
    let Some(Value::Compound(data)) = components.get("minecraft:custom_data") else {
        return false;
    };
    // Only inert player labels on a released ordinary ingredient. Never
    // accept portable contents or namespace-owned fields as paid stock.
    data.iter().all(|(key, value)| {
        !key.contains(':')
            && matches!(
                value,
                Value::String(_)
                    | Value::Byte(_)
                    | Value::Short(_)
                    | Value::Int(_)
                    | Value::Long(_)
                    | Value::Float(_)
                    | Value::Double(_)
            )
    })
}

#[cfg(test)]
mod crafting_component_tests {
    use super::*;

    fn input(id: &str, name: &str, value: Value) -> Vec<u8> {
        fastnbt::to_bytes(&HashMap::from([
            ("id", Value::String(id.into())),
            ("count", Value::Int(1)),
            (
                "components",
                Value::Compound(HashMap::from([(name.into(), value)])),
            ),
        ]))
        .unwrap()
    }

    #[test]
    fn marked_crafting_materials_require_released_plain_items_and_inert_values() {
        let labelled = |id, key: &str, value| {
            input(
                id,
                "minecraft:custom_data",
                Value::Compound(HashMap::from([(key.into(), value)])),
            )
        };
        for id in [
            "alexscaves:pewen_sap",
            "create:andesite_alloy",
            "farmersdelight:straw",
        ] {
            assert!(grid_stack(&labelled(id, "Sample", Value::Int(71))));
            assert!(!grid_stack(&labelled(id, "moddedmc:data", Value::Int(71))));
            assert!(!grid_stack(&labelled(
                id,
                "Nested",
                Value::Compound(HashMap::new())
            )));
        }
        assert!(!grid_stack(&labelled(
            "storagenetwork:master",
            "Sample",
            Value::Int(71)
        )));
        assert!(!grid_stack(&labelled(
            "alexscaves:scrap_metal",
            "Sample",
            Value::Int(71)
        )));
    }

    #[test]
    fn zinc_cooking_matches_only_the_released_plain_recipe_and_result() -> Result<(), String> {
        let labelled = |id, key: &str, value| {
            input(
                id,
                "minecraft:custom_data",
                Value::Compound(HashMap::from([(key.into(), value)])),
            )
        };
        let raw = labelled(COOKING_RAW_ZINC, "PaidZinc", Value::Int(17));
        let result = marker(COOKING_ZINC_INGOT).ok_or("zinc ingot")?;
        assert!(plain_raw_zinc(&raw));
        assert!(plain_zinc_stack(&result));
        assert!(!plain_raw_zinc(&result));
        assert!(!plain_zinc_stack(
            &with_amount(&raw, 65).ok_or("oversized zinc")?
        ));
        assert!(!plain_zinc_stack(&labelled(
            COOKING_RAW_ZINC,
            "create:private",
            Value::Int(1)
        )));
        assert!(!plain_zinc_stack(&labelled(
            COOKING_RAW_ZINC,
            "cargo",
            Value::List(vec![Value::Int(1)]),
        )));
        assert!(!plain_zinc_stack(&input(
            COOKING_RAW_ZINC,
            "minecraft:damage",
            Value::Int(1)
        )));
        assert!(!plain_zinc_stack(&labelled(
            "create:crushed_raw_zinc",
            "PaidZinc",
            Value::Int(17),
        )));
        for (kind, id, ticks) in [
            (
                crafting::CookingKind::Smelting,
                "create:smelting/zinc_ingot_from_raw_ore",
                200,
            ),
            (
                crafting::CookingKind::Blasting,
                "create:blasting/zinc_ingot_from_raw_ore",
                100,
            ),
        ] {
            let mut recipe = crafting::CookingRecipe {
                result: result.clone(),
                id: id.into(),
                ticks,
                experience: 0.7,
            };
            assert!(exact_zinc_recipe_profile(kind, &raw, &recipe));
            assert!(!exact_zinc_recipe_profile(
                crafting::CookingKind::Smoking,
                &raw,
                &recipe
            ));
            recipe.id = "create:changed".into();
            assert!(!exact_zinc_recipe_profile(kind, &raw, &recipe));
            recipe.id = id.into();
            recipe.ticks = ticks + 1;
            assert!(!exact_zinc_recipe_profile(kind, &raw, &recipe));
            recipe.ticks = ticks;
            recipe.experience = 1.0;
            assert!(!exact_zinc_recipe_profile(kind, &raw, &recipe));
            recipe.experience = 0.7;
            recipe.result = labelled(COOKING_ZINC_INGOT, "Unpaid", Value::Int(8));
            assert!(!exact_zinc_recipe_profile(kind, &raw, &recipe));
            recipe.result = marker("minecraft:diamond").ok_or("unrelated output")?;
            assert!(!exact_zinc_recipe_profile(kind, &raw, &recipe));
        }
        Ok(())
    }

    #[test]
    fn selected_crushed_materials_keep_only_inert_marks_and_exact_recipe_results() -> Result<(), String> {
        for (id, output) in [
            ("create:crushed_raw_copper", "minecraft:copper_ingot"),
            ("create:crushed_raw_gold", "minecraft:gold_ingot"),
            ("create:crushed_raw_iron", "minecraft:iron_ingot"),
            ("create:crushed_raw_zinc", "create:zinc_ingot"),
        ] {
            let labelled = |key: &str, value| {
                input(
                    id,
                    "minecraft:custom_data",
                    Value::Compound(HashMap::from([(key.into(), value)])),
                )
            };
            let raw = labelled("PaidCrushed", Value::Int(19));
            assert_eq!(plain_registered_input(&raw), Some(id));
            assert_eq!(registered_cargo_id(&raw), Some(id));
            assert!(plain_registered_input(&labelled("create:private", Value::Int(19))).is_none());
            assert!(plain_registered_input(&labelled("Cargo", Value::List(vec![Value::Int(19)]))).is_none());
            assert!(plain_registered_input(&with_amount(&raw, 65).ok_or("count")?).is_none());
            for kind in [crafting::CookingKind::Smelting, crafting::CookingKind::Blasting] {
                let profile = registered_cooking::for_kind(id, kind).ok_or("released profile")?;
                let mut recipe = crafting::CookingRecipe {
                    id: profile.id.into(),
                    ticks: profile.ticks,
                    experience: profile.experience,
                    result: marker(output).ok_or("plain result")?,
                };
                assert!(exact_registered_profile(profile, &recipe, true));
                assert_eq!(profile.experience.to_bits(), 0.1_f32.to_bits());
                recipe.result = input(output, "minecraft:custom_data", Value::Compound(HashMap::from([
                    ("Unexpected".into(), Value::Int(9)),
                ])));
                assert!(!exact_registered_profile(profile, &recipe, true));
                recipe.result = marker("minecraft:diamond").ok_or("wrong result")?;
                assert!(!exact_registered_profile(profile, &recipe, true));
                recipe.result = marker(output).ok_or("plain result")?;
                recipe.ticks += 1;
                assert!(!exact_registered_profile(profile, &recipe, true));
                // The paid fit seam receives already-scaled time, but still
                // checks the exact original identity and complete result.
                assert!(exact_registered_profile(profile, &recipe, false));
            }
        }
        assert!(plain_registered_input(&marker("create:crushed_raw_tin").ok_or("unsupported")?).is_none());
        Ok(())
    }

    #[test]
    fn only_the_anvil_inputs_accept_ordinary_metadata() {
        let raw = |key: &str| {
            input(
                "minecraft:feather",
                "minecraft:custom_data",
                Value::Compound(HashMap::from([(key.into(), Value::Int(8))])),
            )
        };
        let marked = raw("camp:note");
        assert!(anvil_input(0, &marked));
        assert!(anvil_input(1, &marked));
        assert!(!anvil_input(2, &marked));
        assert!(!safe_stack(&marked));
        for key in ["moddedmc:data", "pumpkin:portable_block_entity"] {
            assert!(!anvil_input(0, &raw(key)));
        }
    }

    #[test]
    fn alchemy_uses_annotated_vanilla_doses_without_accepting_portable_cargo() {
        let marked = |id, key: &str| {
            input(
                id,
                "minecraft:custom_data",
                Value::Compound(HashMap::from([(key.into(), Value::Int(41))])),
            )
        };
        assert!(consumable_dose(&marked("minecraft:honey_bottle", "Med")));
        assert!(consumable_dose(&marked(
            "minecraft:suspicious_stew",
            "Meal"
        )));
        assert!(!safe_stack(&marked("minecraft:honey_bottle", "Med")));
        for id in [
            "othermod:dose",
            "minecraft:bundle",
            "minecraft:red_shulker_box",
        ] {
            assert!(!consumable_dose(&marked(id, "Med")));
        }
        assert!(!consumable_dose(&marked(
            "minecraft:potion",
            "camp:portable"
        )));
        assert!(!consumable_dose(&input(
            "minecraft:potion",
            "minecraft:container",
            Value::List(vec![])
        )));
    }

    #[test]
    fn a_stored_equipment_input_can_leave_without_its_providing_mod() {
        let boots = input("othermod:boots", "minecraft:damage", Value::Int(12));
        let wrapper = fastnbt::to_bytes(&fastnbt::nbt!({"id": ANVIL_ID, "count": 1i32})).unwrap();
        let saved = Anvil {
            slots: [Some(boots.clone()), None],
            ..Anvil::default()
        }
        .encode(&wrapper)
        .unwrap();
        let mut reopened = Anvil::decode(&saved).unwrap();
        assert_eq!(reopened.slots[0].as_deref(), Some(boots.as_slice()));
        assert!(!anvil_input(0, &boots));
        assert!(reopened.replace_inputs(&[Some(boots), None], &[None, None]));
        assert_eq!(reopened.slots, [None, None]);
    }

    #[test]
    fn registered_rename_only_rejects_non_name_mutation_and_unpaid_additions() -> Result<(), String> {
        let base = input(
            "create:goggles",
            "minecraft:custom_data",
            Value::Compound(HashMap::from([("WorkMark".into(), Value::Int(51))])),
        );
        assert!(rename_only_annotations(&base));
        let mut equip = HashMap::from([
            ("slot".into(), Value::String("head".into())),
            ("swappable".into(), Value::Byte(1)),
            ("equip_on_interact".into(), Value::Byte(0)),
        ]);
        assert!(ordinary_humanoid_equippable(&equip));
        equip.insert("allowed_entities".into(), Value::String("minecraft:horse".into()));
        assert!(!ordinary_humanoid_equippable(&equip));
        equip.remove("allowed_entities");
        equip.insert("slot".into(), Value::String("body".into()));
        assert!(!ordinary_humanoid_equippable(&equip));
        equip.insert("slot".into(), Value::String("head".into()));
        equip.insert("swappable".into(), Value::Byte(0));
        assert!(!ordinary_humanoid_equippable(&equip));
        assert!(!rename_only_annotations(&input(
            "create:goggles",
            "minecraft:custom_data",
            Value::Compound(HashMap::from([("create:private".into(), Value::Int(51))])),
        )));
        assert!(!rename_only_annotations(&input(
            "create:goggles",
            "minecraft:equippable",
            Value::Compound(HashMap::new()),
        )));
        assert!(!rename_only_annotations(&input(
            "create:goggles",
            "minecraft:damage",
            Value::Int(1),
        )));
        let mut renamed = stack_fields(&base).ok_or("base")?;
        let Some(Value::Compound(parts)) = renamed.get_mut("components") else {
            return Err("components".into());
        };
        parts.insert(
            "minecraft:custom_name".into(),
            Value::String("Survey goggles".into()),
        );
        let result = fastnbt::to_bytes(&renamed).map_err(|_| "result")?;
        let mut quote = crafting::AnvilResult {
            result,
            levels: 1,
            base_count: 1,
            addition_count: 0,
        };
        assert!(rename_only_annotations(&quote.result));
        assert!(rename_only_result(&base, &quote));
        let mut wrong_name = stack_fields(&quote.result).ok_or("result")?;
        let Some(Value::Compound(parts)) = wrong_name.get_mut("components") else {
            return Err("components".into());
        };
        parts.insert("minecraft:custom_name".into(), Value::Int(1));
        let saved = std::mem::replace(
            &mut quote.result,
            fastnbt::to_bytes(&wrong_name).map_err(|_| "wrong name")?,
        );
        assert!(!rename_only_result(&base, &quote));
        quote.result = saved;
        quote.addition_count = 1;
        assert!(!rename_only_result(&base, &quote));
        quote.addition_count = 0;
        quote.levels = 0;
        assert!(!rename_only_result(&base, &quote));
        quote.levels = 1;
        quote.base_count = 2;
        assert!(!rename_only_result(&base, &quote));
        quote.base_count = 1;
        quote.result = base.clone();
        assert!(!rename_only_result(&base, &quote));
        let Some(Value::Compound(parts)) = renamed.get_mut("components") else {
            return Err("components".into());
        };
        parts.insert("minecraft:repair_cost".into(), Value::Int(1));
        quote.result = fastnbt::to_bytes(&renamed).map_err(|_| "changed result")?;
        assert!(!rename_only_result(&base, &quote));
        let Some(Value::Compound(parts)) = renamed.get_mut("components") else {
            return Err("components".into());
        };
        parts.remove("minecraft:repair_cost");
        if let Some(Value::Compound(data)) = parts.get_mut("minecraft:custom_data") {
            data.insert("WorkMark".into(), Value::Int(52));
        }
        quote.result = fastnbt::to_bytes(&renamed).map_err(|_| "changed marker")?;
        assert!(!rename_only_result(&base, &quote));
        Ok(())
    }

    #[test]
    fn native_equipment_results_preserve_all_non_anvil_components() {
        let base = input(
            "othermod:boots",
            "minecraft:lore",
            Value::List(vec![Value::String("Survey".into())]),
        );
        let mut parts = stack_fields(&base).unwrap();
        let Some(Value::Compound(components)) = parts.get_mut("components") else {
            panic!()
        };
        components.insert("minecraft:repair_cost".into(), Value::Int(1));
        let repaired = fastnbt::to_bytes(&parts).unwrap();
        assert!(same_anvil_equipment(&base, &repaired, false));
        let two = with_amount(&base, 2).unwrap();
        assert!(!same_anvil_equipment(&two, &repaired, false));
        assert!(!same_anvil_equipment(&base, &two, false));
        assert!(!same_anvil_equipment(&two, &two, false));
        assert!(!same_anvil_equipment(
            &base,
            &input("othermod:boots", "minecraft:lore", Value::List(vec![])),
            false
        ));
        assert!(!same_anvil_equipment(
            &base,
            &input(
                "minecraft:paper",
                "minecraft:lore",
                Value::List(vec![Value::String("Survey".into())])
            ),
            false
        ));
    }

    #[test]
    fn interactive_crafting_accepts_authored_components_only_on_non_carriers() {
        let named = |id| {
            input(
                id,
                "minecraft:custom_name",
                Value::String("Field filter".into()),
            )
        };
        assert!(grid_stack(&named("sophisticatedbackpacks:filter_upgrade")));
        assert!(!safe_stack(&named("sophisticatedbackpacks:filter_upgrade")));
        assert!(!grid_stack(&named(
            "sophisticatedbackpacks:netherite_backpack"
        )));
        assert!(!grid_stack(&named("sophisticatedstorage:gold_shulker_box")));
        assert!(!grid_stack(&input(
            "sophisticatedbackpacks:filter_upgrade",
            "minecraft:custom_data",
            Value::Compound(HashMap::from([("RawState".into(), Value::Int(7))])),
        )));
    }
}

impl CraftGrid {
    pub fn decode(raw: &[u8]) -> Option<Self> {
        if single_item_id(raw).as_deref() != Some("sophisticatedbackpacks:crafting_upgrade") {
            return None;
        }
        let state: Self = match tank::field(raw, CRAFT_DATA)? {
            None => Self::default(),
            Some(Value::ByteArray(bytes)) => {
                serde_json::from_slice(&bytes.iter().map(|&v| v as u8).collect::<Vec<_>>()).ok()?
            }
            _ => return None,
        };
        state
            .slots
            .iter()
            .flatten()
            .all(|raw| grid_stack(raw) && amount(raw).is_some())
            .then_some(state)
    }

    pub fn encode(&self, raw: &[u8]) -> Stack {
        tank::set_field(
            raw,
            CRAFT_DATA,
            Value::ByteArray(fastnbt::ByteArray::new(
                serde_json::to_vec(self)
                    .ok()?
                    .into_iter()
                    .map(|v| v as i8)
                    .collect(),
            )),
        )
    }

    pub fn replace_inputs(&mut self, before: &[Stack], slots: &[Stack]) -> bool {
        if before.len() != 9
            || slots.len() != 9
            || before
                .iter()
                .zip(&self.slots)
                .any(|(a, b)| !same_stack(a, b))
            || slots
                .iter()
                .flatten()
                .any(|raw| !grid_stack(raw) || amount(raw).is_none())
        {
            return false;
        }
        self.slots.clone_from_slice(slots);
        true
    }

    fn images(&self) -> Option<Vec<Vec<u8>>> {
        self.slots
            .iter()
            .map(|slot| match slot {
                Some(raw) => with_amount(raw, 1),
                None => Some(Vec::new()),
            })
            .collect()
    }

    pub(super) fn previews(&self, world: World<'_>) -> Option<Vec<Choice>> {
        let grid = self.images()?;
        let recipes = crafting::require()
            .ok()?
            .enumerate_recipes(world, 3, 3, &grid, 45)?
            .matches
            .into_iter()
            .filter(|recipe| ordinary_serializer(recipe) && grid_stack(&recipe.result));
        Some(
            recipes
                .map(|recipe| Choice {
                    result: recipe.result,
                    id: recipe.id,
                    serializer: recipe.serializer,
                })
                .collect(),
        )
    }

    pub(super) fn selected_index(&self, choices: &[Choice]) -> usize {
        self.selected
            .as_ref()
            .and_then(|selected| {
                choices.iter().position(|choice| {
                    if selected.id.is_some() {
                        selected.id == choice.id
                    } else {
                        choice.id.is_none()
                            && selected.serializer == choice.serializer
                            && same_stack(
                                &Some(selected.result.clone()),
                                &Some(choice.result.clone()),
                            )
                    }
                })
            })
            .unwrap_or(0)
    }

    fn select_next(&mut self, choices: &[Choice]) -> bool {
        if choices.len() < 2 {
            return false;
        }
        let index = self.selected_index(choices);
        self.selected = Some(choices[(index + 1) % choices.len()].clone());
        true
    }

    fn apply_inputs(
        &self,
        items: &[Stack],
        cells: &[crafting::PlacementCell],
        max: &impl Fn(&[u8]) -> Option<u32>,
        player: &mut [Stack],
        mut refill: impl FnMut(&mut [Stack], &mut [Stack], &[u8]) -> Option<bool>,
    ) -> Option<(Self, Vec<Stack>)> {
        let mut next = self.clone();
        let mut items = items.to_vec();
        if cells.len() != self.slots.len() || self.slots.iter().all(Option::is_none) {
            return None;
        }
        for (slot, cell) in next.slots.iter_mut().zip(cells) {
            let Some(raw) = slot.as_deref() else { continue };
            if self.refill && cell.remainder.is_none() && refill(&mut items, player, raw)? {
                continue;
            }
            debit(slot, 1)?;
            if let Some(rest) = &cell.remainder {
                if !grid_stack(rest) {
                    return None;
                }
                if slot.is_none() && amount(rest)? <= max(rest)? {
                    *slot = Some(rest.clone());
                } else if let Some(raw) = slot.as_deref().filter(|raw| same_item(raw, rest)) {
                    let total = amount(raw)?.checked_add(amount(rest)?)?;
                    if total <= max(raw)? {
                        *slot = Some(with_amount(raw, total)?);
                    } else {
                        insert_result(player, rest, same_item, max)?;
                    }
                } else {
                    insert_result(player, rest, same_item, max)?;
                }
            }
        }
        Some((next, items))
    }
}

#[derive(Clone, Copy)]
enum RecipePayout {
    Craft,
    Workshop,
    Anvil,
}

#[derive(Clone, Copy)]
struct RecipeStorage {
    payout: RecipePayout,
    base: u32,
    infinity: u8,
    admin: bool,
}

#[derive(Clone, Copy)]
pub(super) enum OutputTarget {
    Backpack,
    Cursor,
    Inventory,
    Shift { storage_first: bool },
}

impl OutputTarget {
    pub(super) fn for_recipe(self, upgrade: &Stack) -> Self {
        if matches!(self, Self::Inventory) {
            Self::Shift {
                storage_first: upgrade.as_deref().is_none_or(shift_into_storage),
            }
        } else {
            self
        }
    }
}

pub(super) fn recipe_index(page: u8) -> Option<usize> {
    craft_index(page)
        .or_else(|| stone_index(page))
        .or_else(|| smith_index(page))
        .or_else(|| anvil_index(page))
}

pub(super) fn shift_into_storage(raw: &[u8]) -> bool {
    match tank::field(raw, SHIFT_STORAGE).flatten() {
        Some(Value::Byte(flag)) => flag != 0,
        _ => Anvil::decode(raw).is_none_or(|state| state.shift_into_storage),
    }
}

pub(super) fn flip_shift_destination(raw: &[u8]) -> Stack {
    tank::set_field(
        raw,
        SHIFT_STORAGE,
        Value::Byte(i8::from(!shift_into_storage(raw))),
    )
}

pub(super) struct RecipeOutput<'a> {
    pub target: OutputTarget,
    pub inventory: &'a mut [Stack],
    pub cursor: &'a mut Stack,
}

impl RecipeOutput<'_> {
    fn insert(
        &mut self,
        storage: RecipeStorage,
        items: &mut [Stack],
        result: &[u8],
        stacks: stacks::ItemStacks,
    ) -> Option<()> {
        let matches =
            |a: &[u8], b: &[u8]| stacks.matches_components(a, b, true, true) == Some(true);
        let max = |raw: &[u8]| stacks.info(raw).map(|info| info.max_count);
        match self.target {
            OutputTarget::Backpack => storage.insert(items, result, matches, &max),
            OutputTarget::Cursor => {
                (storage.insert_output(std::slice::from_mut(self.cursor), result, matches, max)?
                    == 0)
                    .then_some(())
            }
            OutputTarget::Inventory => {
                (storage.insert_output(self.inventory, result, matches, max)? == 0).then_some(())
            }
            OutputTarget::Shift { storage_first } => split_shift_result(
                storage,
                items,
                self.inventory,
                result,
                storage_first,
                matches,
                max,
            ),
        }
    }
}

fn split_shift_result(
    storage: RecipeStorage,
    items: &mut [Stack],
    inventory: &mut [Stack],
    result: &[u8],
    storage_first: bool,
    matches: impl Fn(&[u8], &[u8]) -> bool,
    max: impl Fn(&[u8]) -> Option<u32>,
) -> Option<()> {
    let mut bag = items.to_vec();
    let mut player = inventory.to_vec();
    let mut into_bag = |raw: &[u8]| storage.insert_remaining(&mut bag, raw, &matches, &max);
    let mut into_player = |raw: &[u8]| storage.insert_output(&mut player, raw, &matches, &max);
    let remaining = if storage_first {
        into_bag(result)?
    } else {
        into_player(result)?
    };
    if remaining != 0 {
        let remainder = with_amount(result, remaining)?;
        let remaining = if storage_first {
            into_player(&remainder)?
        } else {
            into_bag(&remainder)?
        };
        if remaining != 0 {
            return None;
        }
    }
    items.clone_from_slice(&bag);
    inventory.clone_from_slice(&player);
    Some(())
}

impl From<u32> for RecipeStorage {
    fn from(base: u32) -> Self {
        Self {
            payout: RecipePayout::Craft,
            base,
            infinity: 0,
            admin: false,
        }
    }
}

impl RecipeStorage {
    fn for_bag(bag: &Bag, admin: bool) -> Self {
        Self {
            payout: RecipePayout::Craft,
            base: stack_effects::base_limit(&bag.upgrades),
            infinity: bag.infinity(),
            admin,
        }
    }

    fn for_workshop(bag: &Bag, admin: bool) -> Self {
        Self {
            payout: RecipePayout::Workshop,
            ..Self::for_bag(bag, admin)
        }
    }

    fn insert_output(
        self,
        slots: &mut [Stack],
        raw: &[u8],
        matches: impl Fn(&[u8], &[u8]) -> bool,
        max: impl Fn(&[u8]) -> Option<u32>,
    ) -> Option<u32> {
        let acceptable = match self.payout {
            RecipePayout::Craft => grid_stack(raw),
            RecipePayout::Workshop => station_recipe_stack(raw),
            RecipePayout::Anvil => anvil_input(0, raw),
        };
        acceptable.then_some(())?;
        distribute(slots, raw, matches, max)
    }

    fn insert(
        self,
        items: &mut [Stack],
        raw: &[u8],
        matches: impl Fn(&[u8], &[u8]) -> bool,
        max: &impl Fn(&[u8]) -> Option<u32>,
    ) -> Option<()> {
        (self.insert_remaining(items, raw, matches, max)? == 0).then_some(())
    }

    fn insert_remaining(
        self,
        items: &mut [Stack],
        raw: &[u8],
        matches: impl Fn(&[u8], &[u8]) -> bool,
        max: &impl Fn(&[u8]) -> Option<u32>,
    ) -> Option<u32> {
        if (self.infinity == 2 && !self.admin)
            || (self.infinity != 0 && !safe_stack(raw))
            || !storage_allows(raw)
        {
            return amount(raw);
        }
        // Occupied infinity slots are immutable seeds. Only an authorized
        // player taking a recipe result may populate a previously empty slot.
        self.insert_output(
            items,
            raw,
            |a, b| self.infinity == 0 && matches(a, b),
            |raw| {
                let native = max(raw)?;
                if self.infinity == 0 {
                    Some(stack_effects::limit(&item_id(raw)?, native, self.base))
                } else {
                    Some(native)
                }
            },
        )
    }

    fn take(
        self,
        items: &mut [Stack],
        raw: &[u8],
        matches: &impl Fn(&[u8], &[u8]) -> bool,
    ) -> Option<bool> {
        if self.infinity == 0 {
            return take_grid_ingredient(items, raw, matches);
        }
        let id = item_id(raw)?;
        Some(items.iter().flatten().any(|seed| {
            safe_stack(seed)
                && item_id(seed).as_ref() == Some(&id)
                && amount(seed).is_some()
                && matches(seed, raw)
        }))
    }
}

pub(super) struct RefillSources {
    children_first: bool,
    nested: Vec<(u64, Bag)>,
}

impl RefillSources {
    pub(super) fn for_menu(world: World<'_>, store: &Store, context: Context) -> Self {
        let id = store.canonical(context.bag);
        let nested = if context.parent.is_none() && inception::inventories_enabled() {
            inception::members(store, id)
                .into_iter()
                .filter(|&child| child != id && no_foreign_carrier(world, None, child))
                .filter_map(|child| Some((child, store.bags.get(&child)?.clone())))
                .collect()
        } else {
            Vec::new()
        };
        let children_first = store.bags.get(&id).is_some_and(inception::children_first);
        Self {
            children_first,
            nested,
        }
    }

    pub(super) fn apply(self, store: &mut Store) {
        store.bags.extend(self.nested);
    }

    fn take(
        &mut self,
        main: &mut [Stack],
        raw: &[u8],
        storage: RecipeStorage,
        native: &impl filters::Native,
    ) -> Option<bool> {
        let matches = |a: &[u8], b: &[u8]| native.components(a, b, true, true) == Some(true);
        if !self.children_first && storage.take(main, raw, &matches)? {
            return Some(true);
        }
        for (_, bag) in &mut self.nested {
            if filters::processing_allowed(bag, true, raw, false, native)
                && RecipeStorage::for_bag(bag, storage.admin).take(&mut bag.items, raw, &matches)?
            {
                return Some(true);
            }
        }
        if self.children_first {
            return storage.take(main, raw, &matches);
        }
        Some(false)
    }
}

fn take_grid_ingredient(
    items: &mut [Stack],
    raw: &[u8],
    matches: &impl Fn(&[u8], &[u8]) -> bool,
) -> Option<bool> {
    let id = item_id(raw)?;
    let Some(source) = items.iter_mut().find(|source| {
        source.as_deref().is_some_and(|candidate| {
            grid_stack(candidate)
                && item_id(candidate).as_ref() == Some(&id)
                && amount(candidate).is_some()
                && matches(candidate, raw)
        })
    }) else {
        return Some(false);
    };
    debit(source, 1)?;
    Some(true)
}

#[allow(clippy::too_many_arguments)]
pub fn execute_grid(
    world: World<'_>,
    bag: &mut Bag,
    output: &mut RecipeOutput<'_>,
    sources: &mut RefillSources,
    index: usize,
    expected: &Stack,
    preview: Option<&Choice>,
    cycle: bool,
    admin: bool,
) -> Result<(), &'static str> {
    let raw = bag
        .upgrades
        .get(index)
        .filter(|raw| same_stack(raw, expected))
        .and_then(Option::as_deref)
        .ok_or("Crafting upgrade changed. Reopen the backpack.")?;
    let mut state = CraftGrid::decode(raw).ok_or("Crafting upgrade unavailable.")?;
    let Some(preview) = preview else {
        state.refill = !state.refill;
        bag.upgrades[index] = Some(
            state
                .encode(raw)
                .ok_or("Crafting upgrade could not be saved.")?,
        );
        return Ok(());
    };
    let choices = state
        .previews(world)
        .ok_or("No matching crafting recipe.")?;
    let current = choices
        .get(state.selected_index(&choices))
        .ok_or("No matching crafting recipe.")?;
    if current.id != preview.id
        || current.serializer != preview.serializer
        || !same_stack(&Some(current.result.clone()), &Some(preview.result.clone()))
    {
        return Err("Crafting result changed. Reopen the backpack.");
    }
    if cycle {
        if !state.select_next(&choices) {
            return Err("No alternate crafting result.");
        }
        bag.upgrades[index] = Some(
            state
                .encode(raw)
                .ok_or("Crafting upgrade could not be saved.")?,
        );
        return Ok(());
    }
    let storage = RecipeStorage::for_bag(bag, admin);
    let craft = crafting::require().map_err(|_| "Native recipe service unavailable.")?;
    let placement = (|| {
        let grid = state.images()?;
        if current.id.is_some() {
            craft.match_selected_placement(
                world,
                3,
                3,
                &grid,
                &crafting::RecipeMatch {
                    id: current.id.clone(),
                    serializer: current.serializer.clone(),
                    result: current.result.clone(),
                },
            )
        } else {
            let first = craft.match_placement(world, 3, 3, &grid)?;
            (first.recipe.id.is_none()
                && first.recipe.serializer == current.serializer
                && first.recipe.result == current.result)
                .then_some(first)
        }
    })()
    .ok_or("Crafting recipe changed. Reopen the backpack.")?;
    let stacks = stacks::require().map_err(|_| "Native stack service unavailable.")?;
    let (next, mut items) = state
        .apply_inputs(
            &bag.items,
            &placement.cells,
            &|raw| stacks.info(raw).map(|i| i.max_count),
            output.inventory,
            |items, player, raw| {
                if sources.take(items, raw, storage, &stacks)? {
                    return Some(true);
                }
                take_grid_ingredient(player, raw, &|a, b| {
                    stacks.matches_components(a, b, true, true) == Some(true)
                })
            },
        )
        .ok_or("Crafting output or remainder does not fit.")?;
    output
        .insert(storage, &mut items, &current.result, stacks)
        .ok_or("Crafting output does not fit.")?;
    let replacement = next
        .encode(raw)
        .ok_or("Crafting upgrade could not be saved.")?;
    bag.upgrades[index] = Some(replacement);
    bag.items = items;
    Ok(())
}
pub const STONE_FIRST_PAGE: u8 = 107;
pub const STONE_OPEN: u64 = 460;
pub const STONE_TAKE: u64 = 467;
pub const STONE_REFILL: u64 = 468;
pub const STONE_SELECT: u64 = 600;
const STONE_DATA: &str = "sophisticatedbackpacks:stonecutter";

pub fn stone_index(page: u8) -> Option<usize> {
    page.checked_sub(STONE_FIRST_PAGE)
        .filter(|&i| i < MAX_UPGRADES)
        .map(usize::from)
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct Stonecutter {
    pub input: Stack,
    #[serde(default)]
    pub refill: bool,
    // The native service exposes results, not recipe IDs. Preserve the
    // input item and exact result, rather than a reload-sensitive index.
    selected: Option<(Vec<u8>, Vec<u8>)>,
}

impl Stonecutter {
    pub fn decode(raw: &[u8]) -> Option<Self> {
        if single_item_id(raw).as_deref() != Some("sophisticatedbackpacks:stonecutter_upgrade") {
            return None;
        }
        let state: Self = match tank::field(raw, STONE_DATA)? {
            None => Self::default(),
            Some(Value::ByteArray(bytes)) => {
                serde_json::from_slice(&bytes.iter().map(|&v| v as u8).collect::<Vec<_>>()).ok()?
            }
            _ => return None,
        };
        state
            .input
            .as_deref()
            .is_none_or(|raw| station_recipe_stack(raw) && amount(raw).is_some())
            .then_some(state)
    }

    pub fn encode(&self, raw: &[u8]) -> Stack {
        tank::set_field(
            raw,
            STONE_DATA,
            Value::ByteArray(fastnbt::ByteArray::new(
                serde_json::to_vec(self)
                    .ok()?
                    .into_iter()
                    .map(|v| v as i8)
                    .collect(),
            )),
        )
    }

    pub fn replace_input(&mut self, before: &Stack, input: &Stack) -> bool {
        if !same_stack(before, &self.input)
            || input
                .as_deref()
                .is_some_and(|raw| !station_recipe_stack(raw) || amount(raw).is_none())
        {
            return false;
        }
        self.input = input.clone();
        true
    }

    fn input_identity(&self) -> Stack {
        with_amount(self.input.as_deref()?, 1)
    }

    pub fn choices(&self, world: World<'_>) -> Vec<Choice> {
        let Some(input) = self.input_identity() else {
            return Vec::new();
        };
        crafting::require()
            .ok()
            .and_then(|craft| craft.stonecutting_results(world, &input, 45))
            .unwrap_or_default()
            .into_iter()
            .filter(|raw| station_recipe_stack(raw) && amount(raw).is_some())
            .map(|result| Choice {
                result,
                id: None,
                serializer: "minecraft:stonecutting".into(),
            })
            .collect()
    }

    fn select(&mut self, choice: &Choice, choices: &[Choice]) -> Option<()> {
        let input = self.input_identity()?;
        let choice = choices
            .iter()
            .find(|c| same_stack(&Some(c.result.clone()), &Some(choice.result.clone())))?;
        self.selected = Some((input, choice.result.clone()));
        Some(())
    }

    pub fn preview<'a>(&self, choices: &'a [Choice]) -> Option<&'a Choice> {
        let (input, result) = self.selected.as_ref()?;
        if item_id(self.input.as_deref()?)? != item_id(input)? {
            return None;
        }
        choices
            .iter()
            .find(|c| same_stack(&Some(c.result.clone()), &Some(result.clone())))
    }

    fn take_inputs(
        &self,
        choices: &[Choice],
        items: &[Stack],
        refill: impl FnOnce(&mut [Stack], &[u8]) -> Option<bool>,
    ) -> Option<(Self, Vec<Stack>)> {
        self.preview(choices)?;
        let mut next = self.clone();
        let mut items = items.to_vec();
        debit(&mut next.input, 1)?;
        if self.refill {
            let input = self.input.as_deref()?;
            // Core BlockConverterUpgradeWrapper.java:86–90 extracts by
            // ItemResource (effective components, including damage).
            if refill(&mut items, input)? {
                next.input = self.input.clone();
            }
        }
        Some((next, items))
    }
}

#[allow(clippy::too_many_arguments)]
pub fn execute_stone(
    world: World<'_>,
    bag: &mut Bag,
    sources: &mut RefillSources,
    output: &mut RecipeOutput<'_>,
    index: usize,
    expected: &Stack,
    choice: Option<&Choice>,
    take: bool,
    admin: bool,
) -> Result<(), &'static str> {
    let raw = bag
        .upgrades
        .get(index)
        .filter(|raw| same_stack(raw, expected))
        .and_then(Option::as_deref)
        .ok_or("Stonecutter upgrade changed. Reopen the backpack.")?;
    let mut state = Stonecutter::decode(raw).ok_or("Stonecutter upgrade unavailable.")?;
    let choices = state.choices(world);
    let mut items = None;
    if take {
        let choice = choice.ok_or("Stonecutting result is unavailable.")?;
        if !state.preview(&choices).is_some_and(|current| {
            same_stack(&Some(current.result.clone()), &Some(choice.result.clone()))
        }) {
            return Err("Stonecutting result changed. Reopen the backpack.");
        }
        let stacks = stacks::require().map_err(|_| "Native stack service unavailable.")?;
        let storage = RecipeStorage::for_workshop(bag, admin);
        let (next, mut after) = state
            .take_inputs(&choices, &bag.items, |items, raw| {
                sources.take(items, raw, storage, &stacks)
            })
            .ok_or("Stonecutting output does not fit.")?;
        output
            .insert(storage, &mut after, &choice.result, stacks)
            .ok_or("Stonecutting output does not fit.")?;
        state = next;
        items = Some(after);
    } else if let Some(choice) = choice {
        state
            .select(choice, &choices)
            .ok_or("Stonecutting recipe changed.")?;
    } else {
        state.refill = !state.refill;
    }
    let replacement = state
        .encode(raw)
        .ok_or("Stonecutter upgrade could not be saved.")?;
    bag.upgrades[index] = Some(replacement);
    if let Some(items) = items {
        bag.items = items;
    }
    Ok(())
}

pub const SMITH_FIRST_PAGE: u8 = 117;
pub const SMITH_OPEN: u64 = 480;
pub const SMITH_TAKE: u64 = 487;
const SMITH_DATA: &str = "sophisticatedbackpacks:smithing";

pub fn smith_index(page: u8) -> Option<usize> {
    page.checked_sub(SMITH_FIRST_PAGE)
        .filter(|&i| i < MAX_UPGRADES)
        .map(usize::from)
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct Smithing {
    pub slots: [Stack; 3],
}

impl Smithing {
    pub fn decode(raw: &[u8]) -> Option<Self> {
        if single_item_id(raw).as_deref() != Some("sophisticatedbackpacks:smithing_upgrade") {
            return None;
        }
        let state: Self = match tank::field(raw, SMITH_DATA)? {
            None => Self::default(),
            Some(Value::ByteArray(bytes)) => {
                serde_json::from_slice(&bytes.iter().map(|&v| v as u8).collect::<Vec<_>>()).ok()?
            }
            _ => return None,
        };
        state
            .slots
            .iter()
            .flatten()
            .all(|raw| station_recipe_stack(raw) && amount(raw).is_some())
            .then_some(state)
    }

    pub fn encode(&self, raw: &[u8]) -> Stack {
        tank::set_field(
            raw,
            SMITH_DATA,
            Value::ByteArray(fastnbt::ByteArray::new(
                serde_json::to_vec(self)
                    .ok()?
                    .into_iter()
                    .map(|v| v as i8)
                    .collect(),
            )),
        )
    }

    pub const ROLES: [crafting::SmithingRole; 3] = [
        crafting::SmithingRole::Template,
        crafting::SmithingRole::Base,
        crafting::SmithingRole::Addition,
    ];

    pub fn menu_accepts(slot: u8, accepts: impl FnOnce(crafting::SmithingRole) -> bool) -> bool {
        Self::ROLES
            .get(usize::from(slot))
            .copied()
            .is_some_and(accepts)
    }

    pub fn replace_inputs(
        &mut self,
        before: &[Stack],
        slots: &[Stack],
        accepts: impl Fn(crafting::SmithingRole, &[u8]) -> bool,
    ) -> bool {
        if before.len() != 3
            || slots.len() != 3
            || before
                .iter()
                .zip(&self.slots)
                .any(|(a, b)| !same_stack(a, b))
            || slots
                .iter()
                .flatten()
                .any(|raw| !station_recipe_stack(raw) || amount(raw).is_none())
        {
            return false;
        }
        for ((old, new), role) in before.iter().zip(slots).zip(Self::ROLES) {
            let Some(raw) = new.as_deref() else {
                continue;
            };
            // Permit removal of inputs saved before role validation or a recipe reload.
            if old
                .as_deref()
                .is_some_and(|old| same_item(old, raw) && amount(raw) <= amount(old))
            {
                continue;
            }
            if !accepts(role, raw) {
                return false;
            }
        }
        self.slots.clone_from_slice(slots);
        true
    }

    fn preview_with(
        &self,
        recipe: impl FnOnce(&[u8], &[u8], &[u8]) -> Option<Vec<u8>>,
    ) -> Option<Choice> {
        let template = with_amount(self.slots[0].as_deref()?, 1)?;
        let base = with_amount(self.slots[1].as_deref()?, 1)?;
        let addition = with_amount(self.slots[2].as_deref()?, 1)?;
        let result = recipe(&template, &base, &addition)?;
        (station_recipe_stack(&result) && amount(&result).is_some()).then_some(Choice {
            result,
            id: None,
            serializer: "minecraft:smithing".into(),
        })
    }

    pub fn preview(&self, world: World<'_>) -> Option<Choice> {
        let craft = crafting::require().ok()?;
        self.preview_with(|template, base, addition| {
            craft.smithing_result(world, template, base, addition)
        })
    }

    fn take_inputs(&self) -> Option<Self> {
        let mut next = self.clone();
        for slot in &mut next.slots {
            debit(slot, 1)?;
        }
        Some(next)
    }
}

pub fn execute_smith(
    world: World<'_>,
    bag: &mut Bag,
    output: &mut RecipeOutput<'_>,
    index: usize,
    expected: &Stack,
    preview: &Choice,
) -> Result<(), &'static str> {
    let raw = bag
        .upgrades
        .get(index)
        .filter(|raw| same_stack(raw, expected))
        .and_then(Option::as_deref)
        .ok_or("Smithing upgrade changed. Reopen the backpack.")?;
    let state = Smithing::decode(raw).ok_or("Smithing upgrade unavailable.")?;
    let current = state.preview(world).ok_or("No matching smithing recipe.")?;
    if !same_stack(&Some(current.result.clone()), &Some(preview.result.clone())) {
        return Err("Smithing result changed. Reopen the backpack.");
    }
    let stacks = stacks::require().map_err(|_| "Native stack service unavailable.")?;
    let next = state.take_inputs().ok_or("Smithing inputs changed.")?;
    let mut items = bag.items.clone();
    output
        .insert(
            RecipeStorage::for_workshop(bag, false),
            &mut items,
            &current.result,
            stacks,
        )
        .ok_or("Smithing output does not fit.")?;
    bag.upgrades[index] = Some(
        next.encode(raw)
            .ok_or("Smithing upgrade could not be saved.")?,
    );
    bag.items = items;
    Ok(())
}

pub const SMELTING_PAGE: u8 = 94;
const SMOKING_PAGE: u8 = 95;
const BLASTING_PAGE: u8 = 96;
const SMELTING_DATA: &str = "sophisticatedbackpacks:smelting";
const MAX_MANUAL_RECIPE_IDS: usize = 4096;

// The existing Host cooking award interface accepts non-vanilla resource IDs.
// Do not let an unsupported ID invalidate the complete genuine paid award.
fn manual_award_id(id: &str) -> bool {
    let Some((namespace, path)) = id.split_once(':') else {
        return false;
    };
    let ordinary = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_.-".contains(&c);
    id.len() <= 256
        && namespace != "minecraft"
        && !namespace.is_empty()
        && !path.is_empty()
        && namespace.bytes().all(ordinary)
        && path.bytes().all(|c| ordinary(c) || c == b'/')
}

fn deserialize_manual_recipes<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, u32>, D::Error> {
    // A malformed new proof field cannot hide otherwise valid paid cargo
    // or XP. Only syntactically valid JSON field data reaches this point.
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

fn remember_manual_recipe(recipes: &mut BTreeMap<String, u32>, id: &str) {
    if manual_award_id(id) && (recipes.len() < MAX_MANUAL_RECIPE_IDS || recipes.contains_key(id)) {
        let count = recipes.entry(id.to_owned()).or_default();
        *count = count.saturating_add(1);
    }
}

#[derive(Clone, Copy)]
struct CookingAdvance {
    record_manual: bool,
    registered: bool,
}

pub(super) struct CookingTake {
    pub(super) xp: u32,
    pub(super) result_taken: bool,
    pub(super) recipes: BTreeMap<String, u32>,
}

pub fn cooking_page_kind(page: u8) -> Option<crafting::CookingKind> {
    use crafting::CookingKind::*;
    Some(match page {
        SMELTING_PAGE => Smelting,
        SMOKING_PAGE => Smoking,
        BLASTING_PAGE => Blasting,
        _ => return None,
    })
}

pub fn basic_cooking_kind(raw: &[u8]) -> Option<crafting::CookingKind> {
    use crafting::CookingKind::*;
    Some(match single_item_id(raw)?.strip_prefix(NS)? {
        "smelting_upgrade" => Smelting,
        "smoking_upgrade" => Smoking,
        "blasting_upgrade" => Blasting,
        _ => return None,
    })
}

pub fn auto_cooking_kind(raw: &[u8]) -> Option<crafting::CookingKind> {
    use crafting::CookingKind::*;
    Some(match single_item_id(raw)?.strip_prefix(NS)? {
        "auto_smelting_upgrade" => Smelting,
        "auto_smoking_upgrade" => Smoking,
        "auto_blasting_upgrade" => Blasting,
        _ => return None,
    })
}

pub fn slot_cooking_kind(raw: &[u8]) -> Option<crafting::CookingKind> {
    basic_cooking_kind(raw).or_else(|| auto_cooking_kind(raw))
}

/// A live upgrade page may preserve its controls when processing only changes
/// the installed cooker's saved runtime state. Compare the complete remaining
/// stack image, including the original wrapper identity and authored data.
pub(super) fn same_cooking_upgrade_projection(before: &Stack, after: &Stack) -> bool {
    if same_stack(before, after) {
        return true;
    }
    let (Some(before), Some(after)) = (before.as_deref(), after.as_deref()) else {
        return false;
    };
    let Some(kind) = slot_cooking_kind(before) else {
        return false;
    };
    if slot_cooking_kind(after) != Some(kind)
        || Smelting::decode(before).is_none()
        || Smelting::decode(after).is_none()
    {
        return false;
    }
    let stable = |raw: &[u8]| {
        let mut fields = stack_fields(raw)?;
        let Value::Compound(components) = fields
            .entry("components".into())
            .or_insert_with(|| Value::Compound(HashMap::new()))
        else {
            return None;
        };
        let Value::Compound(custom) = components
            .entry("minecraft:custom_data".into())
            .or_insert_with(|| Value::Compound(HashMap::new()))
        else {
            return None;
        };
        custom.insert(SMELTING_DATA.into(), Value::Byte(0));
        Some(fields)
    };
    stable(before)
        .zip(stable(after))
        .is_some_and(|(before, after)| before == after)
}

#[cfg(test)]
mod cooking_upgrade_projection_tests {
    use super::*;

    fn marked(id: &str, mark: i32) -> Stack {
        Some(
            fastnbt::to_bytes(&fastnbt::nbt!({
                "id": id,
                "count": 1i32,
                "components": {"minecraft:custom_data": {"CampCookIdentity": mark}}
            }))
            .unwrap(),
        )
    }

    #[test]
    fn cooking_upgrade_projection_only_changes_runtime_field() {
        for id in [
            "sophisticatedbackpacks:smelting_upgrade",
            "sophisticatedbackpacks:smoking_upgrade",
            "sophisticatedbackpacks:blasting_upgrade",
            "sophisticatedbackpacks:auto_smelting_upgrade",
            "sophisticatedbackpacks:auto_smoking_upgrade",
            "sophisticatedbackpacks:auto_blasting_upgrade",
        ] {
            let before = marked(id, 17);
            let raw = before.as_deref().unwrap();
            let mut state = Smelting::decode(raw).unwrap();
            state.progress = 1;
            if let Some(auto) = &mut state.automatic {
                auto.cooldown[0] = 60;
            }
            let after = state.encode(raw);
            assert!(same_cooking_upgrade_projection(&before, &after));
            assert!(same_cooking_upgrade_projection(&after, &after));
            assert!(!same_stack(&before, &after));
            assert!(!same_cooking_upgrade_projection(&before, &None));
            assert!(!same_cooking_upgrade_projection(
                &before,
                &state.encode(marked(id, 18).as_deref().unwrap())
            ));
            assert!(!same_cooking_upgrade_projection(
                &before,
                &tank::set_field(raw, SMELTING_DATA, Value::Int(9))
            ));
            assert!(!same_cooking_upgrade_projection(
                &before,
                &with_amount(after.as_deref().unwrap(), 2)
            ));
        }
        assert!(!same_cooking_upgrade_projection(
            &marked("sophisticatedbackpacks:smelting_upgrade", 17),
            &marked("sophisticatedbackpacks:auto_smelting_upgrade", 17),
        ));
        assert!(!same_cooking_upgrade_projection(
            &marked("sophisticatedbackpacks:smelting_upgrade", 17),
            &marked("sophisticatedbackpacks:smoking_upgrade", 17),
        ));
        assert!(!same_cooking_upgrade_projection(
            &marked("sophisticatedbackpacks:feeding_upgrade", 17),
            &marked("sophisticatedbackpacks:feeding_upgrade", 18),
        ));
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct CookingConfig {
    smelting_speed_multiplier: f64,
    fuel_efficiency_multiplier: f64,
    input_filter_slots: usize,
    input_filter_slots_in_row: usize,
    fuel_filter_slots: usize,
    fuel_filter_slots_in_row: usize,
}

impl Default for CookingConfig {
    fn default() -> Self {
        Self {
            smelting_speed_multiplier: 1.0,
            fuel_efficiency_multiplier: 1.0,
            input_filter_slots: 8,
            input_filter_slots_in_row: 4,
            fuel_filter_slots: 4,
            fuel_filter_slots_in_row: 4,
        }
    }
}

impl CookingConfig {
    fn valid(self) -> bool {
        (0.25..=4.0).contains(&self.smelting_speed_multiplier)
            && (0.25..=4.0).contains(&self.fuel_efficiency_multiplier)
            && (1..=20).contains(&self.input_filter_slots)
            && (1..=20).contains(&self.fuel_filter_slots)
            && (1..=6).contains(&self.input_filter_slots_in_row)
            && (1..=6).contains(&self.fuel_filter_slots_in_row)
    }
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct CookingConfigs {
    smelting_upgrade: CookingConfig,
    smoking_upgrade: CookingConfig,
    blasting_upgrade: CookingConfig,
    auto_smelting_upgrade: CookingConfig,
    auto_smoking_upgrade: CookingConfig,
    auto_blasting_upgrade: CookingConfig,
}

impl CookingConfigs {
    fn for_upgrade(&self, kind: crafting::CookingKind, automatic: bool) -> CookingConfig {
        use crafting::CookingKind::*;
        let config = match (kind, automatic) {
            (Smelting, false) => self.smelting_upgrade,
            (Smoking, false) => self.smoking_upgrade,
            (Blasting, false) => self.blasting_upgrade,
            (Smelting, true) => self.auto_smelting_upgrade,
            (Smoking, true) => self.auto_smoking_upgrade,
            (Blasting, true) => self.auto_blasting_upgrade,
        };
        if config.valid() {
            config
        } else {
            CookingConfig::default()
        }
    }
}

static COOKING_CONFIG: OnceLock<CookingConfigs> = OnceLock::new();
static COMPACTING_SHAPES: OnceLock<CompactingShapes> = OnceLock::new();

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct CompactingShapes {
    additional_compacting_shapes: Vec<String>,
    additional_compacting_shape_overrides: Vec<String>,
}

impl Default for CompactingShapes {
    fn default() -> Self {
        Self {
            additional_compacting_shapes: vec!["111/101/111".into()],
            additional_compacting_shape_overrides: vec![],
        }
    }
}

impl CompactingShapes {
    fn shapes(&self, item: &str) -> impl Iterator<Item = &str> {
        self.additional_compacting_shape_overrides
            .iter()
            .filter_map(move |entry| {
                let (id, shape) = entry.split_once('=')?;
                (id == item).then_some(shape)
            })
            .chain(self.additional_compacting_shapes.iter().map(String::as_str))
    }
}

fn shape_grid(shape: &str, advanced: bool, one: &[u8]) -> Option<(u8, u32, Vec<Vec<u8>>)> {
    let rows: Vec<_> = shape.split('/').collect();
    let width = rows.first()?.len();
    let side = width.max(rows.len());
    if width == 0 || side > if advanced { 3 } else { 2 } {
        return None;
    }
    let mut grid = vec![Vec::new(); side * side];
    let mut count = 0;
    for (row, cells) in rows.iter().enumerate() {
        if cells.len() != width {
            return None;
        }
        for (column, cell) in cells.bytes().enumerate() {
            match cell {
                b'1' => {
                    grid[row * side + column] = one.to_vec();
                    count += 1;
                }
                b'0' => {}
                _ => return None,
            }
        }
    }
    (count > 1).then_some((side as u8, count, grid))
}

pub(super) fn configure() {
    COMPACTING_SHAPES.get_or_init(|| {
        std::fs::read(moddedmc_api::data_dir().join("compacting.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    });
    COOKING_CONFIG.get_or_init(|| {
        match std::fs::read(moddedmc_api::data_dir().join("cooking.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|_| {
                moddedmc_api::warn("Backpacks: invalid cooking.json; using release defaults");
                CookingConfigs::default()
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => CookingConfigs::default(),
            Err(_) => {
                moddedmc_api::warn("Backpacks: cannot read cooking.json; using release defaults");
                CookingConfigs::default()
            }
        }
    });
}

fn cooking_config(kind: crafting::CookingKind, automatic: bool) -> CookingConfig {
    COOKING_CONFIG
        .get()
        .map_or_else(CookingConfig::default, |configs| {
            configs.for_upgrade(kind, automatic)
        })
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct AutoCooking {
    pub input: filters::Filter,
    pub fuel: filters::Filter,
    cooldown: [u32; 3],
}

impl Default for AutoCooking {
    fn default() -> Self {
        Self {
            input: filters::Filter::cooking(8),
            fuel: filters::Filter::cooking(4),
            cooldown: [0; 3],
        }
    }
}

impl AutoCooking {
    fn resize_filters(&mut self, config: CookingConfig) -> Option<()> {
        for (filter, count) in [
            (&mut self.input, config.input_filter_slots),
            (&mut self.fuel, config.fuel_filter_slots),
        ] {
            if filter.templates.len() > 20
                || filter.targets.len() > 20
                || filter
                    .templates
                    .iter()
                    .flatten()
                    .any(|raw| single_item_id(raw).is_none())
            {
                return None;
            }
            filter.templates.resize(count, None);
            filter.targets.resize(count, 0);
        }
        Some(())
    }

    pub fn reset_cooldowns(&mut self) {
        self.cooldown = [0; 3];
    }
}

pub(super) const COOK_INPUT_GHOST: u64 = 650;
pub(super) const COOK_FUEL_GHOST: u64 = 670;

pub(super) fn cooking_filter_layout(
    kind: crafting::CookingKind,
    auto: &AutoCooking,
) -> (Vec<u8>, Vec<u8>) {
    let config = cooking_config(kind, true);
    auto_filter_layout(
        auto.input.templates.len(),
        config.input_filter_slots_in_row,
        auto.fuel.templates.len(),
        config.fuel_filter_slots_in_row,
    )
}

fn auto_filter_layout(
    input: usize,
    input_width: usize,
    fuel: usize,
    fuel_width: usize,
) -> (Vec<u8>, Vec<u8>) {
    let positions = |count: usize, width: usize, row: usize, column: usize| {
        (0..count)
            .map(|index| ((row + index / width) * 9 + column + index % width) as u8)
            .collect::<Vec<_>>()
    };
    // Prefer independent rows at the configured widths. Widen only when the
    // stock menu cannot fit both groups below the three physical slots.
    for extra in 0..=16 {
        for a in input_width..=9 {
            for b in fuel_width..=9 {
                if a - input_width + b - fuel_width != extra {
                    continue;
                }
                let input_rows = input.div_ceil(a);
                let fuel_rows = fuel.div_ceil(b);
                if input_rows + fuel_rows <= 4 {
                    return (
                        positions(input, a, 1, 0),
                        positions(fuel, b, 1 + input_rows, 0),
                    );
                }
                if a + b <= 9 && input_rows.max(fuel_rows) <= 4 {
                    return (positions(input, a, 1, 0), positions(fuel, b, 1, a));
                }
            }
        }
    }
    // At the largest capacities use all free storage cells; the two filter
    // groups remain ordered and their controls occupy the separate bottom row.
    (
        (3..3 + input as u8).collect(),
        (3 + input as u8..3 + (input + fuel) as u8).collect(),
    )
}

pub fn cooking_tab(kind: crafting::CookingKind) -> (u8, &'static str, &'static str) {
    use crafting::CookingKind::*;
    match kind {
        Smelting => (SMELTING_PAGE, "Smelting", "minecraft:furnace"),
        Smoking => (SMOKING_PAGE, "Smoking", "minecraft:smoker"),
        Blasting => (BLASTING_PAGE, "Blasting", "minecraft:blast_furnace"),
    }
}

/// The basic upgrade owns its three slots and its timers, so removing or
/// moving the upgrade preserves the contents without touching bag storage.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct Smelting {
    pub slots: [Stack; 3],
    burn: u32,
    progress: u32,
    recipe: String,
    experience: f32,
    // Only completed, observed manual recipe identities can be settled later.
    // A legacy wrapper without this field keeps its existing XP and cargo.
    #[serde(
        default,
        deserialize_with = "deserialize_manual_recipes",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    manual_recipes: BTreeMap<String, u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automatic: Option<AutoCooking>,
}

impl Smelting {
    pub(super) fn screen_status(&self) -> String {
        if self.progress != 0 {
            format!("Cooking ({} s elapsed)", self.progress.div_ceil(20))
        } else if self.burn != 0 {
            "Fuel burning".to_owned()
        } else {
            String::new()
        }
    }

    pub fn decode(raw: &[u8]) -> Option<Self> {
        slot_cooking_kind(raw)?;
        let mut state = match tank::field(raw, SMELTING_DATA)? {
            None => Self::default(),
            Some(Value::ByteArray(bytes)) => {
                let bytes: Vec<_> = bytes.iter().map(|&v| v as u8).collect();
                serde_json::from_slice::<Self>(&bytes).ok()?
            }
            _ => return None,
        };
        if let Some(kind) = auto_cooking_kind(raw) {
            let auto = state.automatic.get_or_insert_with(AutoCooking::default);
            auto.resize_filters(cooking_config(kind, true))?;
            state.manual_recipes.clear();
        } else {
            state.automatic = None;
            if state.manual_recipes.len() > MAX_MANUAL_RECIPE_IDS
                || state
                    .manual_recipes
                    .iter()
                    .any(|(id, count)| !manual_award_id(id) || *count == 0)
            {
                // Do not infer or repair invalid recipe provenance from XP.
                state.manual_recipes.clear();
            }
        }
        (state.experience.is_finite()
            && state.experience >= 0.0
            && state
                .slots
                .iter()
                .flatten()
                .all(|raw| cooking_cargo_stack(raw) && amount(raw).is_some()))
        .then_some(state)
    }

    pub fn encode(&self, raw: &[u8]) -> Stack {
        let bytes = serde_json::to_vec(self).ok()?;
        tank::set_field(
            raw,
            SMELTING_DATA,
            Value::ByteArray(fastnbt::ByteArray::new(
                bytes.into_iter().map(|v| v as i8).collect(),
            )),
        )
    }

    pub fn in_bag(bag: &Bag) -> Option<(usize, Self)> {
        bag.upgrades
            .iter()
            .enumerate()
            .find_map(|(i, raw)| Some((i, Self::decode(raw.as_deref()?)?)))
    }

    pub fn on_page(bag: &Bag, page: u8) -> Option<(usize, Self)> {
        let kind = cooking_page_kind(page)?;
        let (index, state) = Self::in_bag(bag)?;
        (slot_cooking_kind(bag.upgrades[index].as_deref()?) == Some(kind)).then_some((index, state))
    }

    pub(super) fn replace_slots(
        &mut self,
        world: World<'_>,
        kind: crafting::CookingKind,
        before: &[Stack],
        slots: &[Stack],
        registered: bool,
    ) -> Option<CookingTake> {
        let craft = crafting::require().ok()?;
        let native = stacks::require().ok()?;
        let profiles = ProfileChecks::default();
        let recipe =
            |raw: &[u8]| admitted_cooking_recipe(craft, world, kind, raw, registered, &profiles);
        // The original existing-stack filter exception is not an entitlement
        // to introduce a newly supported registered item into another context.
        for (i, (old, new)) in before.iter().zip(slots).take(2).enumerate() {
            if let Some(raw) = new.as_deref()
                && !workstation_vanilla_stack(raw)
                && !old
                    .as_deref()
                    .is_some_and(|old| same_item(old, raw) && amount(raw) <= amount(old))
                && (i != 0 || recipe(raw).is_none())
            {
                return None;
            }
        }
        let auto = self.automatic.clone();
        self.replace_with(
            before,
            slots,
            |raw| {
                recipe(raw).is_some()
                    && auto
                        .as_ref()
                        .is_none_or(|a| cooking_filter(&a.input, raw, false, &native))
            },
            |raw| {
                admitted_cooking_fuel(craft, kind, raw).is_some()
                    && auto
                        .as_ref()
                        .is_none_or(|a| cooking_filter(&a.fuel, raw, true, &native))
            },
        )
    }

    fn replace_with(
        &mut self,
        before: &[Stack],
        slots: &[Stack],
        input: impl Fn(&[u8]) -> bool,
        fuel: impl Fn(&[u8]) -> bool,
    ) -> Option<CookingTake> {
        if before.len() != 3
            || slots.len() != 3
            || before
                .iter()
                .zip(&self.slots)
                .any(|(a, b)| !same_cooking_stack(a, b))
        {
            return None;
        }
        for (i, (old, new)) in before.iter().zip(slots).enumerate() {
            if same_stack(old, new) {
                continue;
            }
            if let Some(raw) = new {
                if !cooking_cargo_stack(raw) || amount(raw).is_none() {
                    return None;
                }
                // CookingComponentItemHandler accepts an existing resource
                // even when the current input/fuel filter rejects it.
                let existing_allowed = old.as_deref().is_some_and(|old| {
                    same_item(old, raw) && (i < 2 || amount(raw) <= amount(old))
                });
                if !existing_allowed
                    && !match i {
                        0 => input(raw),
                        1 => fuel(raw),
                        _ => false,
                    }
                {
                    return None;
                }
            }
        }
        let xp = if same_stack(&before[2], &slots[2]) {
            0
        } else {
            crafting::take_cooking_experience(&mut self.experience)
        };
        let result_taken = before[2]
            .as_deref()
            .and_then(amount)
            .is_some_and(|n| slots[2].as_deref().and_then(amount).unwrap_or(0) < n);
        // One real removal settles this exact completed ledger, even if a
        // later context cannot publish player-specific recipe awards.
        let recipes = if result_taken {
            std::mem::take(&mut self.manual_recipes)
        } else {
            BTreeMap::new()
        };
        self.slots.clone_from_slice(slots);
        Some(CookingTake {
            xp,
            result_taken,
            recipes,
        })
    }

    fn advance(
        &mut self,
        ticks: u32,
        mode: CookingAdvance,
        recipe: impl Fn(&[u8]) -> Option<crafting::CookingRecipe>,
        fuel: impl Fn(&[u8]) -> Option<(u32, Vec<u8>)>,
        max: impl Fn(&[u8]) -> Option<u32>,
        matches: impl Fn(&[u8], &[u8]) -> bool,
    ) {
        for _ in 0..ticks {
            let matching = self.slots[0].as_deref().and_then(&recipe);
            let Some(recipe) = matching else {
                self.burn = self.burn.saturating_sub(1);
                self.progress = 0;
                self.recipe.clear();
                continue;
            };
            if self.recipe != recipe.id {
                self.recipe.clone_from(&recipe.id);
                self.progress = 0;
            }
            let mut output = self.slots[2].clone();
            // The live recipe closure proved the exact selected provider data
            // before scaling its duration. Never let a registered input take
            // the legacy vanilla-output path merely because its result is vanilla.
            // An exact admitted result must fit its entire copied destination.
            let input = self.slots[0].as_deref();
            let fits = if input
                .and_then(item_id)
                .is_some_and(|id| id.starts_with("minecraft:"))
            {
                insert_matching(
                    std::slice::from_mut(&mut output),
                    &recipe.result,
                    &matches,
                    &max,
                )
            } else if mode.registered
                && input
                    .and_then(plain_registered_input)
                    .and_then(|id| registered_cooking::for_recipe(id, &recipe.id))
                    .is_some_and(|profile| exact_registered_profile(profile, &recipe, false))
            {
                insert_result(
                    std::slice::from_mut(&mut output),
                    &recipe.result,
                    &matches,
                    &max,
                )
            } else {
                None
            }
            .is_some();
            if self.burn == 0
                && fits
                && let Some(raw) = self.slots[1].as_deref()
                && let Some((burn, remainder)) = fuel(raw)
                && burn > 0
            {
                self.burn = burn;
                self.slots[1] = if remainder.is_empty() {
                    amount(raw)
                        .filter(|&n| n > 1)
                        .and_then(|n| with_amount(raw, n - 1))
                } else {
                    Some(remainder)
                };
            }
            if self.burn > 0 {
                self.burn -= 1;
                if fits {
                    self.progress += 1;
                    if self.progress >= recipe.ticks {
                        let input = self.slots[0].take().expect("recipe has input");
                        if item_id(&input).as_deref() == Some("minecraft:wet_sponge")
                            && self.slots[1].as_deref().and_then(item_id).as_deref()
                                == Some("minecraft:bucket")
                        {
                            self.slots[1] = marker("minecraft:water_bucket");
                        }
                        self.slots[0] = amount(&input)
                            .filter(|&n| n > 1)
                            .and_then(|n| with_amount(&input, n - 1));
                        self.slots[2] = output;
                        self.experience += recipe.experience;
                        if mode.record_manual {
                            remember_manual_recipe(&mut self.manual_recipes, &recipe.id);
                        }
                        self.progress = 0;
                    }
                }
            } else {
                self.progress = self.progress.saturating_sub(2);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn advance_kind(
        &mut self,
        kind: crafting::CookingKind,
        ticks: u32,
        mode: CookingAdvance,
        config: CookingConfig,
        recipe: impl Fn(crafting::CookingKind, &[u8]) -> Option<crafting::CookingRecipe>,
        fuel: impl Fn(crafting::CookingKind, &[u8]) -> Option<(u32, Vec<u8>)>,
        max: impl Fn(&[u8]) -> Option<u32>,
        matches: impl Fn(&[u8], &[u8]) -> bool,
    ) {
        self.advance(
            ticks,
            mode,
            |raw| {
                let mut recipe = recipe(kind, raw)?;
                // Java CookingLogic applies the wrapper's 0.5 modifier to
                // the smoking/blasting recipe's own duration.
                let modifier = if kind == crafting::CookingKind::Smelting {
                    1.0
                } else {
                    0.5
                };
                recipe.ticks =
                    (f64::from(recipe.ticks) * modifier / config.smelting_speed_multiplier) as u32;
                Some(recipe)
            },
            // Native fuel lookup already applies the fast-cooking modifier.
            |raw| {
                let (burn, remainder) = fuel(kind, raw)?;
                let burn = (f64::from(burn) * config.fuel_efficiency_multiplier
                    / config.smelting_speed_multiplier) as u32;
                Some((burn, remainder))
            },
            max,
            matches,
        );
    }
}

#[cfg(test)]
mod manual_cooking_award_tests {
    use super::*;

    #[test]
    fn exact_registered_zinc_output_fits_before_any_fuel_or_input_debit() -> Result<(), String> {
        let input = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": COOKING_RAW_ZINC, "count": 2i32,
            "components": {"minecraft:custom_data": {"PaidZinc": 17i32}}
        }))
        .map_err(|_| "two marked raw zinc")?;
        let coal = marker("minecraft:coal").ok_or("coal")?;
        let ingot = marker(COOKING_ZINC_INGOT).ok_or("zinc ingot")?;
        let id = "create:blasting/zinc_ingot_from_raw_ore";
        let make_recipe = |raw: &[u8], id: &str| {
            plain_raw_zinc(raw).then(|| crafting::CookingRecipe {
                result: ingot.clone(),
                id: id.into(),
                ticks: 100,
                experience: 0.7,
            })
        };
        let recipe = |raw: &[u8]| make_recipe(raw, id);
        let fuel = |_: &[u8]| Some((1600, Vec::new()));
        let max = |_: &[u8]| Some(64);
        let root = Smelting {
            slots: [Some(input), Some(coal), None],
            ..Default::default()
        };
        let denied = CookingAdvance {
            record_manual: true,
            registered: false,
        };
        let admitted = CookingAdvance {
            record_manual: true,
            registered: true,
        };
        let mut legacy = root.clone();
        legacy.advance(200, denied, recipe, fuel, max, same_item);
        assert_eq!(legacy.slots, root.slots);
        assert_eq!(legacy.burn, 0);
        assert_eq!(legacy.experience.to_bits(), 0.0_f32.to_bits());
        assert!(legacy.manual_recipes.is_empty());

        let mut wrong = root.clone();
        wrong.advance(
            200,
            admitted,
            |raw| make_recipe(raw, "create:other"),
            fuel,
            max,
            same_item,
        );
        assert_eq!(wrong.slots, root.slots);
        assert_eq!(wrong.burn, 0);
        assert!(wrong.manual_recipes.is_empty());

        let mut full = root.clone();
        full.slots[2] = with_amount(&ingot, 64);
        let unchanged = full.slots.clone();
        full.advance(200, admitted, recipe, fuel, max, same_item);
        assert_eq!(full.slots, unchanged);
        assert_eq!(full.burn, 0);
        assert!(full.manual_recipes.is_empty());

        let mut near_full = root.clone();
        near_full.slots[2] = with_amount(&ingot, 63);
        near_full.advance(200, admitted, recipe, fuel, max, same_item);
        assert_eq!(near_full.slots[0].as_deref().and_then(amount), Some(1));
        assert_eq!(near_full.slots[2].as_deref().and_then(amount), Some(64));
        assert_eq!(near_full.experience.to_bits(), 0.7_f32.to_bits());
        assert_eq!(near_full.manual_recipes.get(id), Some(&1));

        let mut manual = root.clone();
        manual.advance(200, admitted, recipe, fuel, max, same_item);
        assert!(manual.slots[0].is_none() && manual.slots[1].is_none());
        let result = manual.slots[2].as_deref().ok_or("real result")?;
        assert_eq!(item_id(result).as_deref(), Some(COOKING_ZINC_INGOT));
        assert_eq!(amount(result), Some(2));
        assert_eq!(manual.burn, 1400);
        assert_eq!(manual.experience.to_bits(), 1.4_f32.to_bits());
        assert_eq!(manual.manual_recipes.get(id), Some(&2));

        let mut automatic = root;
        automatic.advance(
            200,
            CookingAdvance {
                record_manual: false,
                registered: true,
            },
            recipe,
            fuel,
            max,
            same_item,
        );
        assert!(automatic.slots[0].is_none() && automatic.slots[1].is_none());
        assert_eq!(automatic.slots[2].as_deref().and_then(amount), Some(2));
        assert_eq!(automatic.experience.to_bits(), 1.4_f32.to_bits());
        assert!(automatic.manual_recipes.is_empty());
        Ok(())
    }

    #[test]
    fn selected_registered_inputs_cannot_pay_a_vanilla_result_without_the_exact_profile() -> Result<(), String> {
        for (id, expected) in [
            ("create:crushed_raw_copper", "minecraft:copper_ingot"),
            ("create:crushed_raw_gold", "minecraft:gold_ingot"),
            ("create:crushed_raw_iron", "minecraft:iron_ingot"),
            ("create:crushed_raw_zinc", "create:zinc_ingot"),
        ] {
            let raw = fastnbt::to_bytes(&fastnbt::nbt!({
                "id": id, "count": 2i32,
                "components": {"minecraft:custom_data": {"PaidCrushed": 19i32}}
            })).map_err(|_| "two marked ingredients")?;
            let output = marker(expected).ok_or("ordinary output")?;
            let profile = registered_cooking::for_kind(id, crafting::CookingKind::Blasting)
                .ok_or("release profile")?;
            let make_recipe = || crafting::CookingRecipe {
                id: profile.id.into(),
                ticks: profile.ticks,
                experience: profile.experience,
                result: output.clone(),
            };
            let recipe = |_: &[u8]| Some(make_recipe());
            let fuel = |_: &[u8]| Some((1600, Vec::new()));
            let max = |_: &[u8]| Some(64);
            let root = Smelting {
                slots: [Some(raw), Some(marker("minecraft:coal").ok_or("fuel")?), None],
                ..Default::default()
            };
            let mut denied = root.clone();
            denied.advance(200, CookingAdvance { record_manual: true, registered: false },
                recipe, fuel, max, same_item);
            assert_eq!(denied.slots, root.slots);
            assert_eq!(denied.burn, 0);
            assert!(denied.manual_recipes.is_empty());

            let mode = CookingAdvance { record_manual: true, registered: true };
            let mut wrong = root.clone();
            wrong.advance(200, mode, |_| {
                let mut recipe = make_recipe();
                recipe.id = "create:unreviewed".into();
                Some(recipe)
            }, fuel, max, same_item);
            assert_eq!(wrong.slots, root.slots);
            assert_eq!(wrong.burn, 0);
            assert!(wrong.manual_recipes.is_empty());

            let mut full = root.clone();
            full.slots[2] = with_amount(&output, 64);
            let before = full.slots.clone();
            full.advance(200, mode, recipe, fuel, max, same_item);
            assert_eq!(full.slots, before);
            assert_eq!(full.burn, 0);
            assert!(full.manual_recipes.is_empty());

            let mut near = root.clone();
            near.slots[2] = with_amount(&output, 63);
            near.advance(200, mode, recipe, fuel, max, same_item);
            assert_eq!(near.slots[0].as_deref().and_then(amount), Some(1));
            assert_eq!(near.slots[2].as_deref().and_then(amount), Some(64));
            assert_eq!(near.experience.to_bits(), profile.experience.to_bits());
            assert_eq!(near.manual_recipes.get(profile.id), Some(&1));

            let mut paid = root.clone();
            paid.advance(200, mode, recipe, fuel, max, same_item);
            assert!(paid.slots[0].is_none() && paid.slots[1].is_none());
            assert_eq!(paid.slots[2].as_deref().and_then(item_id).as_deref(), Some(expected));
            assert_eq!(paid.slots[2].as_deref().and_then(amount), Some(2));
            assert_eq!(paid.experience.to_bits(), (profile.experience * 2.).to_bits());
            assert_eq!(paid.manual_recipes.get(profile.id), Some(&2));

            let mut automatic = root;
            automatic.advance(200, CookingAdvance {record_manual:false, registered:true},
                recipe, fuel, max, same_item);
            assert_eq!(automatic.slots[2].as_deref().and_then(amount), Some(2));
            assert_eq!(automatic.experience.to_bits(), (profile.experience * 2.).to_bits());
            assert!(automatic.manual_recipes.is_empty());
        }
        Ok(())
    }

    #[test]
    fn records_completed_manual_recipes_and_settles_once() -> Result<(), String> {
        let potato = marker("minecraft:potato").ok_or("potato")?;
        let carrot = marker("minecraft:carrot").ok_or("carrot")?;
        let gold = marker("minecraft:gold_ingot").ok_or("gold")?;
        let plank = marker("minecraft:oak_planks").ok_or("fuel")?;
        let recipe = |raw: &[u8]| {
            let (id, experience) = match item_id(raw)?.as_str() {
                "minecraft:potato" => ("xp_fixture:paid", 1.0),
                "minecraft:carrot" => ("xp_fixture:retired", 128.0),
                _ => return None,
            };
            Some(crafting::CookingRecipe {
                result: gold.clone(),
                id: id.to_owned(),
                ticks: 1,
                experience,
            })
        };
        let max = |_: &[u8]| Some(64);
        let fuel = |_: &[u8]| Some((10, Vec::new()));
        let accept = |_: &[u8]| true;
        let mut state = Smelting::default();
        state.slots[0] = with_amount(&potato, 2);
        state.slots[1] = Some(plank.clone());
        let manual = CookingAdvance {
            record_manual: true,
            registered: false,
        };
        state.advance(2, manual, recipe, fuel, max, same_item);
        state.slots[0] = Some(carrot);
        state.advance(1, manual, recipe, fuel, max, same_item);
        assert_eq!(state.slots[2].as_deref().and_then(amount), Some(3));
        assert_eq!(state.manual_recipes.get("xp_fixture:paid"), Some(&2));
        assert_eq!(state.manual_recipes.get("xp_fixture:retired"), Some(&1));
        let wrapper = marker("sophisticatedbackpacks:blasting_upgrade").ok_or("wrapper")?;
        let encoded = state.encode(&wrapper).ok_or("encoded")?;
        state = Smelting::decode(&encoded).ok_or("decoded")?;
        let before = state.slots.clone();
        let unchanged = state
            .replace_with(&before, &before, accept, accept)
            .ok_or("unchanged")?;
        assert!(!unchanged.result_taken);
        assert!(unchanged.recipes.is_empty());
        assert_eq!(state.manual_recipes.len(), 2);
        let mut after = before.clone();
        after[2] = with_amount(&gold, 1);
        let first = state
            .replace_with(&before, &after, accept, accept)
            .ok_or("paid partial")?;
        assert_eq!(first.xp, 130);
        assert!(first.result_taken);
        assert_eq!(first.recipes.get("xp_fixture:paid"), Some(&2));
        assert_eq!(first.recipes.get("xp_fixture:retired"), Some(&1));
        assert!(state.manual_recipes.is_empty());
        let before = after.clone();
        after[2] = None;
        let second = state
            .replace_with(&before, &after, accept, accept)
            .ok_or("paid remainder")?;
        assert_eq!(second.xp, 0);
        assert!(second.result_taken);
        assert!(second.recipes.is_empty());
        assert!(state.manual_recipes.is_empty());
        let mut automatic = Smelting::default();
        automatic.slots[0] = Some(potato);
        automatic.slots[1] = Some(plank);
        automatic.advance(
            1,
            CookingAdvance {
                record_manual: false,
                registered: false,
            },
            recipe,
            fuel,
            max,
            same_item,
        );
        assert_eq!(automatic.slots[2].as_deref().and_then(amount), Some(1));
        assert!(automatic.manual_recipes.is_empty());
        Ok(())
    }

    #[test]
    fn legacy_and_unsupported_provenance_never_become_recipe_awards() -> Result<(), String> {
        let mut state = Smelting::default();
        for id in [
            "minecraft:blasting",
            "Invalid:no",
            "missing_namespace",
            "xp_fixture:",
        ] {
            remember_manual_recipe(&mut state.manual_recipes, id);
        }
        assert!(state.manual_recipes.is_empty());
        let wrapper = marker("sophisticatedbackpacks:blasting_upgrade").ok_or("wrapper")?;
        state.slots[2] = marker("minecraft:gold_ingot");
        state.experience = 7.0;
        let old = state.encode(&wrapper).ok_or("old wrapper")?;
        let legacy = Smelting::decode(&old).ok_or("legacy decode")?;
        assert_eq!(legacy.slots, state.slots);
        assert_eq!(legacy.experience.to_bits(), state.experience.to_bits());
        assert!(legacy.manual_recipes.is_empty());
        for malformed in [
            serde_json::json!([]),
            serde_json::json!({"xp_fixture:paid": -1}),
            serde_json::json!("invalid"),
            serde_json::json!({"xp_fixture:forged_zero": 0}),
        ] {
            let mut image = serde_json::to_value(&state).map_err(|e| e.to_string())?;
            image
                .as_object_mut()
                .ok_or("saved cooking image")?
                .insert("manual_recipes".into(), malformed);
            let payload = serde_json::to_vec(&image).map_err(|e| e.to_string())?;
            let invalid = tank::set_field(
                &wrapper,
                SMELTING_DATA,
                Value::ByteArray(fastnbt::ByteArray::new(
                    payload.into_iter().map(|v| v as i8).collect(),
                )),
            )
            .ok_or("malformed proof wrapper")?;
            let decoded = Smelting::decode(&invalid).ok_or("malformed proof decode")?;
            assert_eq!(decoded.slots, state.slots);
            assert_eq!(decoded.experience.to_bits(), state.experience.to_bits());
            assert!(decoded.manual_recipes.is_empty());
        }
        Ok(())
    }
}

// A regenerated fuel remainder was saved with no component patch; the native
// menu serializes that exact same item with an explicit empty patch. Do not
// relax the count, item ID or any nonempty authored component.
fn same_cooking_stack(a: &Stack, b: &Stack) -> bool {
    let fields = |raw: &[u8]| {
        let mut fields = stack_fields(raw)?;
        if matches!(fields.get("components"), Some(Value::Compound(patch)) if patch.is_empty()) {
            fields.remove("components");
        }
        Some(fields)
    };
    same_stack(a, b)
        || match (a.as_deref(), b.as_deref()) {
            (Some(a), Some(b)) => fields(a).is_some_and(|a| fields(b).is_some_and(|b| a == b)),
            _ => false,
        }
}

fn cooking_filter(
    filter: &filters::Filter,
    raw: &[u8],
    empty_allow: bool,
    native: &impl filters::Native,
) -> bool {
    if empty_allow && filter.allow && filter.templates.iter().all(Option::is_none) {
        return true;
    }
    filter.matches(raw, &[], &settings::Settings::default(), native) == Some(true)
}

fn pull_cooking_slot(
    inventories: &mut [(u64, Bag)],
    owner: u64,
    slot: &mut Stack,
    valid: impl Fn(&[u8]) -> bool,
    max: &impl Fn(&[u8]) -> Option<u32>,
    native: &impl filters::Native,
) -> bool {
    let Some(template) = slot.clone().or_else(|| {
        inventories
            .iter()
            .flat_map(|(_, bag)| bag.items.iter().flatten())
            .find(|raw| valid(raw))
            .cloned()
    }) else {
        return false;
    };
    if !valid(&template) {
        return false;
    }
    let Some(limit) = max(&template) else {
        return false;
    };
    let initial = slot.as_deref().and_then(amount).unwrap_or(0);
    let mut remaining = limit.saturating_sub(initial);
    for (id, bag) in inventories.iter_mut() {
        if remaining == 0 {
            break;
        }
        if !filters::processing_allowed(bag, *id != owner, &template, false, native) {
            continue;
        }
        let mut trial = bag.clone();
        if let Some(moved) = transfers::extract(&mut trial, &template, remaining, native)
            && moved > 0
        {
            remaining -= moved;
            *bag = trial;
        }
    }
    let count = limit.saturating_sub(remaining);
    if count <= initial {
        return false;
    }
    *slot = with_amount(&template, count);
    true
}

fn push_cooking_slot(
    inventories: &mut [(u64, Bag)],
    owner: u64,
    slot: &mut Stack,
    max: &impl Fn(&[u8]) -> Option<u32>,
    native: &impl filters::Native,
) -> bool {
    let Some(raw) = slot.as_deref() else {
        return false;
    };
    if !storage_allows(raw) {
        return false;
    }
    let Some(count) = amount(raw) else {
        return false;
    };
    let Some(limit) = max(raw) else { return false };
    let mut remaining = count;
    for (id, bag) in inventories.iter_mut() {
        if remaining == 0 {
            break;
        }
        if !filters::processing_allowed(bag, *id != owner, raw, true, native) {
            continue;
        }
        let mut trial = bag.clone();
        if let Some(left) = transfers::insert(&mut trial, raw, remaining, limit, native)
            && left < remaining
        {
            schedule_insert_compaction(&mut trial, &bag.items);
            remaining = left;
            *bag = trial;
        }
    }
    if remaining == count {
        return false;
    }
    *slot = if remaining == 0 {
        None
    } else {
        with_amount(raw, remaining)
    };
    true
}

impl Smelting {
    #[allow(clippy::too_many_arguments)]
    fn advance_auto(
        &mut self,
        inventories: &mut [(u64, Bag)],
        owner: u64,
        ticks: u32,
        kind: crafting::CookingKind,
        config: CookingConfig,
        recipe: impl Fn(crafting::CookingKind, &[u8]) -> Option<crafting::CookingRecipe>,
        fuel: impl Fn(crafting::CookingKind, &[u8]) -> Option<(u32, Vec<u8>)>,
        max: impl Fn(&[u8]) -> Option<u32>,
        native: &impl filters::Native,
        registered: bool,
    ) -> (bool, bool) {
        let Some(mut auto) = self.automatic.take() else {
            return (false, false);
        };
        let mut pushed = false;
        let mut moved = false;
        for _ in 0..ticks {
            if auto.cooldown[0] > 0 {
                auto.cooldown[0] -= 1;
            } else {
                if self.slots[2]
                    .as_deref()
                    .is_none_or(|raw| registered || workstation_vanilla_stack(raw))
                    && push_cooking_slot(inventories, owner, &mut self.slots[2], &max, native)
                {
                    pushed = true;
                    moved = true;
                } else {
                    auto.cooldown[0] = 60;
                }
                if self.slots[1].as_deref().is_some_and(|raw| {
                    (registered || workstation_vanilla_stack(raw)) && fuel(kind, raw).is_none()
                }) {
                    moved |=
                        push_cooking_slot(inventories, owner, &mut self.slots[1], &max, native);
                }
            }
            for (i, filter) in [(1, &auto.fuel), (0, &auto.input)] {
                let cooldown = &mut auto.cooldown[i + 1];
                if *cooldown > 0 {
                    *cooldown -= 1;
                } else if !pull_cooking_slot(
                    inventories,
                    owner,
                    &mut self.slots[i],
                    |raw| {
                        (workstation_vanilla_stack(raw)
                            || (i == 0 && registered && plain_registered_input(raw).is_some()))
                            && cooking_filter(filter, raw, i == 1, native)
                            && if i == 1 {
                                fuel(kind, raw).is_some()
                            } else {
                                recipe(kind, raw).is_some()
                            }
                    },
                    &max,
                    native,
                ) {
                    *cooldown = 60;
                } else {
                    moved = true;
                }
            }
            self.advance_kind(
                kind,
                1,
                CookingAdvance {
                    record_manual: false,
                    registered,
                },
                config,
                &recipe,
                &fuel,
                &max,
                |a, b| native.components(a, b, true, true) == Some(true),
            );
        }
        self.automatic = Some(auto);
        (pushed, moved)
    }
}

fn smelting_tick(world: World<'_>, bag: &mut Bag, ticks: u32, registered: bool) -> bool {
    if !bag
        .upgrades
        .iter()
        .flatten()
        .any(|raw| slot_cooking_kind(raw).is_some())
    {
        return false;
    }
    let mut inventories = [(0, bag.clone())];
    if !smelting_tick_inventory(world, &mut inventories, 0, ticks, true, true, registered) {
        return false;
    }
    let [(_, trial)] = inventories;
    *bag = trial;
    true
}

/// The caller publishes the validated inventories and cooking state together.
/// A child-installed upgrade still uses its own bag.
pub(super) fn smelting_tick_ordered(
    world: World<'_>,
    store: &mut Store,
    owner: u64,
    allowed: &[u64],
    ticks: u32,
    direct_registered_context: bool,
) -> bool {
    if !store.bags.get(&owner).is_some_and(|bag| {
        bag.upgrades
            .iter()
            .flatten()
            .any(|raw| slot_cooking_kind(raw).is_some())
    }) {
        return false;
    }
    // The caller already proved the unique physical root. Keep this new
    // recipe in that unlinked, non-nested ordinary single bank only.
    let registered = direct_registered_context
        && allowed == [owner]
        && store.bags.get(&owner).is_some_and(ordinary_registered_cooking_bag);
    let use_items = inception::inventories_enabled();
    let use_tanks = inception::upgrades_enabled();
    let order = inception::ordered(store, owner, allowed, use_items || use_tanks);
    if order.as_slice() == [owner] {
        return store
            .bags
            .get_mut(&owner)
            .is_some_and(|bag| smelting_tick(world, bag, ticks, registered));
    }
    let Some(mut inventories) = order
        .into_iter()
        .map(|id| Some((id, store.bags.get(&id)?.clone())))
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    if !smelting_tick_inventory(
        world,
        &mut inventories,
        owner,
        ticks,
        use_items,
        use_tanks,
        false,
    ) {
        return false;
    }
    for (id, bag) in inventories {
        store.bags.insert(id, bag);
    }
    true
}

// Fluid handlers follow the contained-upgrade switch, independently of the
// item inventory switch. Retain fractional XP and every unaccepted millibucket.
fn push_cooking_xp(
    inventories: &mut [(u64, Bag)],
    owner: u64,
    use_tanks: bool,
    experience: &mut f32,
) {
    let offered = (*experience * 20.0) as u32;
    let mut remaining = offered;
    for (id, bag) in inventories {
        if remaining == 0 {
            break;
        }
        if *id != owner && !use_tanks {
            continue;
        }
        if let Some(accepted) = tank::transfer_bag(bag, xp::FLUID, remaining, true) {
            remaining -= accepted;
        }
    }
    *experience = (*experience - (offered - remaining) as f32 / 20.0).max(0.0);
}

fn smelting_tick_inventory(
    world: World<'_>,
    inventories: &mut [(u64, Bag)],
    owner: u64,
    ticks: u32,
    use_items: bool,
    use_tanks: bool,
    registered: bool,
) -> bool {
    let Some(owner_index) = inventories.iter().position(|(id, _)| *id == owner) else {
        return false;
    };
    let bag = &inventories[owner_index].1;
    let Some((index, mut state)) = Smelting::in_bag(bag) else {
        return false;
    };
    let (Ok(craft), Ok(stacks)) = (crafting::require(), stacks::require()) else {
        return false;
    };
    let before = state.clone();
    let Some(kind) = bag.upgrades[index].as_deref().and_then(slot_cooking_kind) else {
        return false;
    };
    let config = cooking_config(kind, state.automatic.is_some());
    let profiles = ProfileChecks::default();
    let recipe =
        |kind, raw: &[u8]| admitted_cooking_recipe(craft, world, kind, raw, registered, &profiles);
    let fuel = |kind, raw: &[u8]| admitted_cooking_fuel(craft, kind, raw);
    let max = |raw: &[u8]| {
        with_amount(raw, 1)
            .and_then(|raw| stacks.info(&raw))
            .map(|i| i.max_count)
    };
    let mut moved = false;
    if state.automatic.is_some() {
        if bag.cooking.busy() || bag.infinity() != 0 {
            return false;
        }
        let (pushed, changed) = state.advance_auto(
            if use_items {
                &mut *inventories
            } else {
                &mut inventories[owner_index..=owner_index]
            },
            owner,
            ticks,
            kind,
            config,
            recipe,
            fuel,
            max,
            &stacks,
            registered,
        );
        moved = changed;
        if pushed {
            push_cooking_xp(inventories, owner, use_tanks, &mut state.experience);
        }
    } else {
        let record_manual = bag.infinity() == 0 && !bag.has_inception() && !bag.has_children();
        state.advance_kind(
            kind,
            ticks,
            CookingAdvance {
                record_manual,
                registered,
            },
            config,
            recipe,
            fuel,
            |raw| stacks.info(raw).map(|i| i.max_count),
            |a, b| stacks.matches_components(a, b, true, true) == Some(true),
        );
    }
    if state == before && !moved {
        return false;
    }
    let trial = &mut inventories[owner_index].1;
    let Some(raw) = trial.upgrades[index]
        .as_deref()
        .and_then(|raw| state.encode(raw))
    else {
        return false;
    };
    trial.upgrades[index] = Some(raw);
    true
}
const ANVIL_ID: &str = "sophisticatedbackpacks:anvil_upgrade";
const ANVIL_DATA: &str = "sophisticatedbackpacks:anvil";

pub fn anvil_index(page: u8) -> Option<usize> {
    page.checked_sub(ANVIL_FIRST_PAGE)
        .filter(|&i| i < MAX_UPGRADES)
        .map(usize::from)
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Anvil {
    pub slots: [Stack; 2],
    pub name: Option<String>,
    #[serde(default = "anvil_shift_default")]
    pub shift_into_storage: bool,
}

const fn anvil_shift_default() -> bool {
    true
}

impl Default for Anvil {
    fn default() -> Self {
        Self {
            slots: [None, None],
            name: None,
            shift_into_storage: true,
        }
    }
}

impl Anvil {
    pub fn decode(raw: &[u8]) -> Option<Self> {
        if single_item_id(raw).as_deref() != Some(ANVIL_ID) {
            return None;
        }
        let state = match tank::field(raw, ANVIL_DATA)? {
            None => Self::default(),
            Some(Value::ByteArray(bytes)) => {
                let bytes: Vec<_> = bytes.iter().map(|&v| v as u8).collect();
                serde_json::from_slice::<Self>(&bytes).ok()?
            }
            _ => return None,
        };
        (state.slots.iter().enumerate().all(|(slot, stack)| {
            stack.as_deref().is_none_or(|raw| {
                processing_stack(raw, StackPolicy::anvil(slot)) && amount(raw).is_some()
            })
        }) && state.name.as_deref().is_none_or(valid_anvil_name)
            && (state.slots[0].is_some() || state.name.is_none()))
        .then_some(state)
    }

    pub fn encode(&self, raw: &[u8]) -> Stack {
        let bytes = serde_json::to_vec(self).ok()?;
        tank::set_field(
            raw,
            ANVIL_DATA,
            Value::ByteArray(fastnbt::ByteArray::new(
                bytes.into_iter().map(|v| v as i8).collect(),
            )),
        )
    }

    pub fn replace_inputs(&mut self, before: &[Stack], slots: &[Stack]) -> bool {
        if before.len() != 2
            || slots.len() != 2
            || before
                .iter()
                .zip(&self.slots)
                .any(|(a, b)| !same_stack(a, b))
            || slots.iter().enumerate().any(|(slot, stack)| {
                !same_stack(stack, &before[slot])
                    && stack
                        .as_deref()
                        .is_some_and(|raw| !anvil_input(slot, raw) || amount(raw).is_none())
            })
        {
            return false;
        }
        if slots[0].is_none() || self.slots[0].is_none() {
            self.name = None;
        }
        self.slots.clone_from_slice(slots);
        true
    }

    pub fn preview(&self, player: moddedmc_api::Player<'_>) -> Option<crafting::AnvilResult> {
        let base = self.slots[0].as_deref()?;
        let admission = anvil_admission(0, base)?;
        if self.slots[1]
            .as_deref()
            .is_some_and(|raw| !anvil_input(1, raw))
            || (admission == AnvilAdmission::RenameOnly
                && (self.slots[1].is_some() || self.name.is_none()))
        {
            return None;
        }
        let result = crafting::require().ok()?.anvil_result(
            player,
            base,
            self.slots[1].as_deref().unwrap_or_default(),
            self.name.as_deref(),
        )?;
        if admission == AnvilAdmission::RenameOnly && !rename_only_result(base, &result) {
            return None;
        }
        // The release uses the actual vanilla AnvilMenu. When its base has
        // custom data, a paid result must return the same physical item and
        // verbatim tag values. Never synthesize them on a native result.
        if let Some(data) = custom_data(base).filter(|data| !data.is_empty())
            && (item_id(base) != item_id(&result.result)
                || custom_data(&result.result).as_ref() != Some(&data))
        {
            return None;
        }
        if !item_id(base)?.starts_with("minecraft:")
            && !same_anvil_equipment(base, &result.result, self.name.is_some())
        {
            return None;
        }
        Some(result)
    }

    fn apply_inputs(&self, result: &crafting::AnvilResult) -> Option<Self> {
        if result.base_count == 0 || result.levels <= 0 {
            return None;
        }
        let mut next = self.clone();
        debit(&mut next.slots[0], u32::from(result.base_count))?;
        if result.addition_count != 0 {
            debit(&mut next.slots[1], u32::from(result.addition_count))?;
        }
        if next.slots[0].is_none() {
            next.name = None;
        }
        Some(next)
    }
}

pub fn valid_anvil_name(name: &str) -> bool {
    name.encode_utf16().count() <= 50 && name.chars().all(|c| c >= ' ' && c != '\u{7f}')
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Craft,
    Stonecut,
    Smith,
    VoidFilter,
    Anvil,
    Cook,
}

impl Operation {
    pub fn from_tag(tag: u64) -> Option<Self> {
        Some(match tag {
            CRAFT => Self::Craft,
            STONECUT => Self::Stonecut,
            SMITH => Self::Smith,
            VOID_FILTER => Self::VoidFilter,
            ANVIL => Self::Anvil,
            COOK => Self::Cook,
            _ => return None,
        })
    }

    fn enabled(self, bag: &Bag) -> bool {
        if self == Self::Cook {
            return cooking_upgrade(bag).is_some() && Smelting::in_bag(bag).is_none();
        }
        bag.upgrades.iter().flatten().any(|raw| {
            let id = single_item_id(raw);
            matches!(
                (self, id.as_deref().and_then(|id| id.strip_prefix(NS))),
                (Self::Craft, Some("crafting_upgrade"))
                    | (Self::Stonecut, Some("stonecutter_upgrade"))
                    | (Self::Smith, Some("smithing_upgrade"))
                    | (Self::Anvil, Some("anvil_upgrade"))
                    | (
                        Self::VoidFilter,
                        Some("void_upgrade" | "advanced_void_upgrade")
                    )
            )
        })
    }
}

pub fn enabled(bag: &Bag) -> bool {
    [
        Operation::Craft,
        Operation::Stonecut,
        Operation::Smith,
        Operation::VoidFilter,
        Operation::Anvil,
        Operation::Cook,
    ]
    .into_iter()
    .any(|op| op.enabled(bag))
}

pub fn controls(bag: &Bag) -> impl Iterator<Item = (u8, u64, &'static str, &'static str)> + '_ {
    [
        (
            Operation::Craft,
            48,
            CRAFT,
            "minecraft:crafting_table",
            "Open the crafting upgrade grid",
        ),
        (
            Operation::Stonecut,
            50,
            STONECUT,
            "minecraft:stonecutter",
            "Open the stonecutter upgrade",
        ),
        (
            Operation::Smith,
            52,
            SMITH,
            "minecraft:smithing_table",
            "Open the smithing upgrade",
        ),
        (
            Operation::VoidFilter,
            47,
            VOID_FILTER,
            "minecraft:lava_bucket",
            "Set first void filter from slot 1; empty clears",
        ),
        (
            Operation::Anvil,
            51,
            ANVIL,
            "minecraft:anvil",
            "Open anvil upgrade",
        ),
        (
            Operation::Cook,
            49,
            COOK,
            "minecraft:furnace",
            "Start cooking slot 1 with fuel in slot 2",
        ),
    ]
    .into_iter()
    .filter_map(|(op, slot, tag, icon, label)| op.enabled(bag).then_some((slot, tag, icon, label)))
}

pub fn icon(id: &str, label: &str) -> Stack {
    fastnbt::to_bytes(&HashMap::from([
        ("id", Value::String(id.into())),
        ("count", Value::Int(1)),
        (
            "components",
            Value::Compound(HashMap::from([(
                "minecraft:custom_name".into(),
                Value::String(label.into()),
            )])),
        ),
    ]))
    .ok()
}

/// Keep recipe operations away from opaque carrier identities, mod item
/// finishers and container stacks until their complete transaction contracts
/// are available. Native ordinary vanilla recipes are still datapack driven.
pub(super) fn safe_stack(raw: &[u8]) -> bool {
    processing_stack(raw, StackPolicy::Vanilla)
}

/// The released slots delegate to the native AnvilMenu. Inert custom data
/// stays on the base and on any unspent material. Other processing keeps its
/// stricter recipe policy.
pub(super) fn anvil_input(slot: usize, raw: &[u8]) -> bool {
    anvil_admission(slot, raw).is_some()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AnvilAdmission {
    Ordinary,
    RenameOnly,
}

fn anvil_admission(slot: usize, raw: &[u8]) -> Option<AnvilAdmission> {
    if slot >= 2 || !processing_stack(raw, StackPolicy::anvil(slot)) {
        return None;
    }
    let id = item_id(raw)?;
    if id.starts_with("minecraft:") {
        return Some(AnvilAdmission::Ordinary);
    }
    // Ask about the registered item itself, not attributes written onto the offered stack.
    let host = HOST.get()?;
    let reg = host.stacks.registry_id(&id)?;
    if host.stacks.registry_name(reg).as_deref() != Some(&id) {
        return None;
    }
    let plain = fastnbt::to_bytes(&fastnbt::nbt!({"id": &id, "count": 1i32})).ok()?;
    let info = host.stacks.info(&plain)?;
    if tier(&id).is_some() || upgrade(&id) {
        return None;
    }
    // Some released repair ingredients are registered ordinary blocks. The
    // stack policy has already rejected carried inventories and private donor
    // state; the native quote, not the item/block distinction, owns matching.
    // Likewise, a genuine durable mod tool may have no vanilla tool, weapon
    // or equippable component. Check the immutable prototype rather than
    // guessing from its carrier or accepting damage added to a plain item.
    if slot == 1 && info.max_count > 1 {
        return Some(AnvilAdmission::Ordinary);
    }
    if info.block || info.max_count != 1 || amount(raw) != Some(1) {
        return None;
    }
    if host
        .stacks
        .component(&plain, "minecraft:max_damage")
        .is_some()
    {
        return Some(AnvilAdmission::Ordinary);
    }

    // Ordinary nondurable wearable equipment, such as the released goggles,
    // may enter only the base for a pure name change. The real registered
    // prototype must be equippable without carrying an inline inventory.
    (slot == 0
        && info.count == 1
        && rename_only_annotations(raw)
        && rename_only_prototype(host.stacks, &plain))
        .then_some(AnvilAdmission::RenameOnly)
}

fn rename_only_annotations(raw: &[u8]) -> bool {
    let Some(fields) = stack_fields(raw) else {
        return false;
    };
    if fields.get("count") != Some(&Value::Int(1))
        || !fields
            .keys()
            .all(|key| matches!(key.as_str(), "id" | "count" | "components"))
    {
        return false;
    }
    match fields.get("components") {
        None => true,
        Some(Value::Compound(components)) => components.iter().all(|(key, value)| {
            match key.as_str() {
                "minecraft:custom_name" | "minecraft:item_name" => matches!(value, Value::String(_)),
                "minecraft:lore" => {
                    matches!(value, Value::List(lines) if lines.iter().all(|line| matches!(line, Value::String(_))))
                }
                "minecraft:custom_data" => simple_material_annotations(&fields),
                "minecraft:repair_cost" => matches!(value, Value::Int(cost) if *cost > 0),
                _ => false,
            }
        }),
        _ => false,
    }
}

fn ordinary_humanoid_equippable(equip: &HashMap<String, Value>) -> bool {
    matches!(
        equip.get("slot"),
        Some(Value::String(slot)) if matches!(slot.as_str(), "head" | "chest" | "legs" | "feet")
    ) && equip.get("swappable") == Some(&Value::Byte(1))
        && equip.get("equip_on_interact") == Some(&Value::Byte(0))
        && !equip.contains_key("allowed_entities")
}

fn rename_only_prototype(stacks: ItemStacks, plain: &[u8]) -> bool {
    let Some(Value::Compound(equip)) = stacks
        .component(plain, "minecraft:equippable")
        .and_then(|bytes| fastnbt::from_bytes::<HashMap<String, Value>>(&bytes).ok())
        .and_then(|mut root| root.remove("value"))
    else {
        return false;
    };
    ordinary_humanoid_equippable(&equip)
        && stacks.component(plain, "minecraft:enchantments").is_some()
        && [
            "minecraft:container",
            "minecraft:container_loot",
            "minecraft:bundle_contents",
            "minecraft:block_entity_data",
            "minecraft:entity_data",
            "minecraft:bucket_entity_data",
            "minecraft:charged_projectiles",
            "minecraft:custom_data",
            "minecraft:food",
            "minecraft:consumable",
            "minecraft:use_remainder",
            "minecraft:death_protection",
            "minecraft:stored_enchantments",
        ]
        .iter()
        .all(|key| stacks.component(plain, key).is_none())
}

fn rename_only_result(base: &[u8], quote: &crafting::AnvilResult) -> bool {
    if quote.base_count != 1
        || quote.addition_count != 0
        || quote.levels <= 0
        || !rename_only_annotations(&quote.result)
    {
        return false;
    }
    let without_name = |raw: &[u8]| {
        let mut fields = stack_fields(raw)?;
        if fields.get("count") != Some(&Value::Int(1)) {
            return None;
        }
        let mut name = None;
        if let Some(Value::Compound(components)) = fields.get_mut("components") {
            name = components.remove("minecraft:custom_name");
            if components.is_empty() {
                fields.remove("components");
            }
        }
        Some((fields, name))
    };
    without_name(base).is_some_and(|(before, old_name)| {
        without_name(&quote.result).is_some_and(|(after, new_name)| {
            before == after && old_name != new_name
        })
    })
}

// The native Anvil owns damage, enchantments, prior work and an explicit rename.
// No registered item may turn into its display carrier, pick up an ingredient's
// private data, or lose any other authored component at the payment boundary.
fn same_anvil_equipment(base: &[u8], result: &[u8], rename: bool) -> bool {
    let stable = |raw: &[u8]| {
        let mut stack = stack_fields(raw)?;
        if stack.get("count") != Some(&Value::Int(1)) {
            return None;
        }
        if let Some(Value::Compound(components)) = stack.get_mut("components") {
            for key in [
                "minecraft:damage",
                "minecraft:enchantments",
                "minecraft:repair_cost",
            ] {
                components.remove(key);
            }
            if rename {
                components.remove("minecraft:custom_name");
            }
            if components.is_empty() {
                stack.remove("components");
            }
        }
        Some(stack)
    };
    stable(base).is_some_and(|a| stable(result).is_some_and(|b| a == b))
}

/// Interactive recipes delegate to the native matrix, including exact components.
/// Ordinary vanilla annotations may travel through it; private carrier data and
/// inline inventories must never become ordinary crafting or recipe stock.
pub(super) fn workstation_vanilla_stack(raw: &[u8]) -> bool {
    processing_stack(raw, StackPolicy::AnnotatedVanilla)
}

/// The placed and carried native workshop menus accept registered recipe
/// stacks without interpreting another mod's private state. Apply the same
/// policy to accepted inputs, saved inputs, native choices and the paid output.
pub(super) fn station_recipe_stack(raw: &[u8]) -> bool {
    processing_stack(raw, StackPolicy::RegisteredWorkshop)
}

#[cfg(test)]
const COOKING_RAW_ZINC: &str = registered_cooking::RAW_ZINC;
#[cfg(test)]
const COOKING_ZINC_INGOT: &str = registered_cooking::ZINC_INGOT;

// The selected Create inputs are released base Item factories and native
// ordinary item registrations. Retain only inert scalar payer labels, never
// a carrier archive, arbitrary component patch, or another mod's data.
fn ordinary_material_fields(fields: &HashMap<String, Value>) -> bool {
    if !matches!(fields.get("count"), Some(Value::Int(count)) if (1..=64).contains(count))
        || !fields
            .keys()
            .all(|key| matches!(key.as_str(), "id" | "count" | "components"))
    {
        return false;
    }
    match fields.get("components") {
        None => true,
        Some(Value::Compound(patch)) if patch.is_empty() => true,
        Some(Value::Compound(patch)) if patch.len() == 1 => simple_material_annotations(fields),
        _ => false,
    }
}

fn plain_registered_input(raw: &[u8]) -> Option<&'static str> {
    let fields = stack_fields(raw)?;
    let Value::String(id) = fields.get("id")? else { return None };
    let input = registered_cooking::input_id(id)?;
    ordinary_material_fields(&fields).then_some(input)
}

fn registered_cargo_id(raw: &[u8]) -> Option<&'static str> {
    let fields = stack_fields(raw)?;
    let Value::String(id) = fields.get("id")? else { return None };
    let selected = if id == registered_cooking::ZINC_INGOT {
        registered_cooking::ZINC_INGOT
    } else {
        registered_cooking::input_id(id)?
    };
    ordinary_material_fields(&fields).then_some(selected)
}

fn ordinary_material_native_profile(id: &str) -> bool {
    let Some(host) = HOST.get() else {
        return false;
    };
    let Some(registry) = host.stacks.registry_id(id) else {
        return false;
    };
    let Some(plain) = marker(id) else {
        return false;
    };
    host.stacks.registry_name(registry).as_deref() == Some(id)
        && host
            .stacks
            .info(&plain)
            .is_some_and(|info| info.count == 1 && info.max_count == 64 && !info.block)
        && [
            "minecraft:container",
            "minecraft:bundle_contents",
            "minecraft:block_entity_data",
            "minecraft:entity_data",
            "minecraft:bucket_entity_data",
            "minecraft:charged_projectiles",
            "minecraft:max_damage",
            "minecraft:equippable",
            "minecraft:food",
            "minecraft:consumable",
            "minecraft:use_remainder",
        ]
        .iter()
        .all(|component| host.stacks.component(&plain, component).is_none())
        // The new four inputs have exact ordinary base Item registration;
        // don't widen that authority to a default private component.
        && (matches!(id, registered_cooking::RAW_ZINC | registered_cooking::ZINC_INGOT)
            || host.stacks.component(&plain, "minecraft:custom_data").is_none())
}

pub(super) fn ordinary_registered_cooking_context(ctx: Context) -> bool {
    ctx.parent.is_none()
        && ctx.placed.is_none()
        && ctx.link.is_none()
        && ctx.guest_holder.is_none()
        && !ctx.admin
        && ctx.infinity == 0
        && !ctx.inception
}

pub(super) fn ordinary_registered_cooking_bag(bag: &Bag) -> bool {
    bag.valid()
        && bag.infinity() == 0
        && !bag.has_inception()
        && !bag.has_children()
        && bag.upgrades.iter().flatten().count() == 1
}

pub(super) fn registered_cooking_input(raw: &[u8]) -> bool {
    plain_registered_input(raw).is_some_and(ordinary_material_native_profile)
}

pub(super) fn cooking_menu_stack(ctx: Context, slot: u8, raw: &[u8]) -> bool {
    workstation_vanilla_stack(raw)
        || (slot == 0
            && ordinary_registered_cooking_context(ctx)
            && registered_cooking_main(ctx)
            && registered_cooking_input(raw))
}

/// Saved paid registered material stays accessible after the carrier context
/// changes. Its next processing step still needs the direct live authority.
pub(super) fn cooking_cargo_stack(raw: &[u8]) -> bool {
    workstation_vanilla_stack(raw)
        || registered_cargo_id(raw).is_some_and(ordinary_material_native_profile)
}

fn exact_plain_registered_result(raw: &[u8], output: &str) -> bool {
    stack_fields(raw).is_some_and(|fields| {
        matches!(fields.get("id"), Some(Value::String(id)) if id == output)
            && fields.get("count") == Some(&Value::Int(1))
            && fields
                .keys()
                .all(|key| matches!(key.as_str(), "id" | "count" | "components"))
            && fields
                .get("components")
                .is_none_or(|patch| matches!(patch, Value::Compound(patch) if patch.is_empty()))
    })
}

fn exact_registered_profile(
    profile: &registered_cooking::Profile,
    recipe: &crafting::CookingRecipe,
    check_ticks: bool,
) -> bool {
    recipe.id == profile.id
        && (!check_ticks || recipe.ticks == profile.ticks)
        && recipe.experience.to_bits() == profile.experience.to_bits()
        && exact_plain_registered_result(&recipe.result, profile.output)
}

#[cfg(test)]
fn plain_zinc_stack(raw: &[u8]) -> bool {
    matches!(registered_cargo_id(raw), Some(COOKING_RAW_ZINC | COOKING_ZINC_INGOT))
}

#[cfg(test)]
fn plain_raw_zinc(raw: &[u8]) -> bool {
    plain_registered_input(raw) == Some(COOKING_RAW_ZINC)
}

#[cfg(test)]
fn exact_zinc_recipe_profile(
    kind: crafting::CookingKind,
    input: &[u8],
    recipe: &crafting::CookingRecipe,
) -> bool {
    plain_raw_zinc(input)
        && registered_cooking::for_kind(COOKING_RAW_ZINC, kind)
            .is_some_and(|profile| exact_registered_profile(profile, recipe, true))
}

// Reuse the per-cooking-pass proof, keyed by the real input identity. One
// successful profile can never authorize a different registered ingredient.
type ProfileChecks = std::cell::RefCell<BTreeMap<&'static str, bool>>;

fn admitted_cooking_recipe(
    craft: crafting::Crafting,
    world: World<'_>,
    kind: crafting::CookingKind,
    raw: &[u8],
    registered: bool,
    profiles: &ProfileChecks,
) -> Option<crafting::CookingRecipe> {
    if workstation_vanilla_stack(raw) {
        let recipe = craft.cooking_recipe(world, kind, raw)?;
        return workstation_vanilla_stack(&recipe.result).then_some(recipe);
    }
    if !registered {
        return None;
    }
    let input = plain_registered_input(raw)?;
    let profile = registered_cooking::for_kind(input, kind)?;
    let supported = *profiles.borrow_mut().entry(input).or_insert_with(|| {
        ordinary_material_native_profile(input)
            && (profile.output.starts_with("minecraft:")
                || ordinary_material_native_profile(profile.output))
    });
    if !supported {
        return None;
    }
    let recipe = craft.cooking_recipe(world, kind, raw)?;
    // Verify the live registry's exact selected recipe before any debit or
    // duration scaling; the checked-in provider data never installs a recipe.
    exact_registered_profile(profile, &recipe, true).then_some(recipe)
}

fn admitted_cooking_fuel(
    craft: crafting::Crafting,
    kind: crafting::CookingKind,
    raw: &[u8],
) -> Option<(u32, Vec<u8>)> {
    if !workstation_vanilla_stack(raw) {
        return None;
    }
    let (ticks, remainder) = craft.cooking_fuel(kind, raw)?;
    (remainder.is_empty() || workstation_vanilla_stack(&remainder)).then_some((ticks, remainder))
}

/// A vanilla potion or meal can carry inert owner labels without becoming a container.
pub(super) fn consumable_dose(raw: &[u8]) -> bool {
    processing_stack(raw, StackPolicy::AnnotatedVanilla)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StackPolicy {
    Vanilla,
    AnnotatedVanilla,
    RegisteredWorkshop,
    AnvilBase,
    AnvilAddition,
}

impl StackPolicy {
    fn anvil(slot: usize) -> Self {
        if slot == 0 {
            Self::AnvilBase
        } else {
            Self::AnvilAddition
        }
    }

    fn is_anvil(self) -> bool {
        matches!(self, Self::AnvilBase | Self::AnvilAddition)
    }

    fn keeps_annotation(self, namespace: &str, key: &str) -> bool {
        if self == Self::Vanilla || key.starts_with("moddedmc:") || key.starts_with("pumpkin:") {
            return false;
        }
        if self.is_anvil() && namespace == "minecraft" {
            return true;
        }
        let Some((owner, _)) = key.split_once(':') else {
            return true;
        };
        // Only the retained base may have data belonging to the equipped
        // mod. The paid result must preserve it exactly; nothing may copy
        // opaque data from a consumed donor or take an archive carrier.
        self == Self::AnvilBase && owner == namespace
    }
}

fn processing_stack(raw: &[u8], policy: StackPolicy) -> bool {
    let Some(fields) = stack_fields(raw) else {
        return false;
    };
    let Some(Value::String(id)) = fields.get("id") else {
        return false;
    };
    let Some((namespace, path)) = id.split_once(':') else {
        return false;
    };
    if (namespace != "minecraft"
        && !policy.is_anvil()
        && (policy != StackPolicy::RegisteredWorkshop
            || tier(id).is_some()
            || upgrade(id)
            || !fields
                .keys()
                .all(|k| matches!(k.as_str(), "id" | "count" | "components"))))
        || path.ends_with("shulker_box")
        || path.ends_with("bundle")
    {
        return false;
    }
    match fields.get("components") {
        None => true,
        Some(Value::Compound(components)) => components.iter().all(|(key, value)| {
            key.starts_with("minecraft:")
                && !matches!(
                    key.as_str(),
                    "minecraft:container"
                        | "minecraft:bundle_contents"
                        | "minecraft:block_entity_data"
                        | "minecraft:entity_data"
                        | "minecraft:bucket_entity_data"
                        | "minecraft:charged_projectiles"
                )
                && (key != "minecraft:custom_data"
                    || matches!(value, Value::Compound(data) if data.keys().all(|key| policy.keeps_annotation(namespace, key))))
        }),
        _ => false,
    }
}

fn amount(raw: &[u8]) -> Option<u32> {
    match stack_fields(raw)?.get("count")? {
        Value::Int(n) => u32::try_from(*n).ok().filter(|n| *n > 0),
        _ => None,
    }
}

pub(super) fn with_amount(raw: &[u8], count: u32) -> Option<Vec<u8>> {
    let mut fields = stack_fields(raw)?;
    fields.insert("count".into(), Value::Int(i32::try_from(count).ok()?));
    fastnbt::to_bytes(&fields).ok()
}

fn same_item(a: &[u8], b: &[u8]) -> bool {
    match (stack_fields(a), stack_fields(b)) {
        (Some(mut a), Some(mut b)) => {
            a.remove("count");
            b.remove("count");
            a == b
        }
        _ => false,
    }
}

pub fn has_void(bag: &Bag) -> bool {
    Operation::VoidFilter.enabled(bag)
}

/// Import the old bag-level template only when the upgrade has no settings.
/// A configured upgrade always wins over the obsolete archive field.
pub(super) fn migrate_void_filter(bag: &mut Bag) {
    let Some(template) = bag.void_filter.take() else {
        return;
    };
    if !safe_stack(&template) {
        return;
    }
    if let Some(upgrade) = bag.upgrades.iter_mut().flatten().find(|upgrade| {
        filters::kind(upgrade).is_some_and(|(kind, _, _)| kind == filters::Kind::Void)
    }) && !filters::Filter::has_saved_settings(upgrade)
        && let Some(mut filter) = filters::Filter::read(upgrade)
    {
        filter.set_template(0, Some(&template));
        if let Some(saved) = filter.write(upgrade) {
            *upgrade = saved;
        }
    }
}

/// A disabled or empty allowlist never destroys items. Identity-bearing and
/// container stacks remain outside all destructive processing.
pub(super) fn void_matches(
    bag: &Bag,
    raw: &[u8],
    mode: filters::VoidMode,
    in_gui: bool,
    native: &impl filters::Native,
) -> bool {
    safe_stack(raw)
        && bag.upgrades.iter().flatten().any(|upgrade| {
            filters::kind(upgrade).is_some_and(|(kind, _, _)| kind == filters::Kind::Void)
                && filters::Filter::read(upgrade).is_some_and(|filter| {
                    filter.enabled
                        && filter.void_mode == mode
                        && (!in_gui || filter.void_in_gui)
                        && filter.matches(raw, &bag.items, &bag.settings, native) == Some(true)
                })
        })
}

/// The overflow lookup uses item identity and the same upgrade's selected
/// component and damage flags, regardless of its primary filter match mode.
pub(super) fn slot_overflow_matches(bag: &Bag, raw: &[u8], native: &impl filters::Native) -> bool {
    safe_stack(raw)
        && bag.upgrades.iter().flatten().any(|upgrade| {
            filters::kind(upgrade).is_some_and(|(kind, _, _)| kind == filters::Kind::Void)
                && filters::Filter::read(upgrade).is_some_and(|filter| {
                    filter.enabled
                        && filter.void_mode == filters::VoidMode::SlotOverflow
                        && filter.matches(raw, &bag.items, &bag.settings, native) == Some(true)
                        && bag.items.iter().flatten().any(|existing| {
                            item_id(existing) == item_id(raw)
                                && ((!filter.components && !filter.durability)
                                    || native.components(
                                        existing,
                                        raw,
                                        filter.components,
                                        filter.durability,
                                    ) == Some(true))
                        })
                })
        })
}

/// Record exact post-click preimages. A later click, filter change or upgrade
/// removal cannot cause an unrelated stack to be destroyed.
pub(super) fn schedule_gui_void(
    bag: &mut Bag,
    page: u8,
    before: &[Stack],
    after: &[Stack],
    native: &impl filters::Native,
) {
    if bag.infinity() != 0 {
        return;
    }
    let start = usize::from(if page == PAGE { 0 } else { page }) * PAGE_SIZE;
    for (i, (old, new)) in before.iter().zip(after).enumerate() {
        if same_stack(old, new) {
            continue;
        }
        let index = start + i;
        bag.pending_void.remove(&index);
        if let Some(raw) = new
            && void_matches(bag, raw, filters::VoidMode::Always, true, native)
        {
            bag.pending_void.insert(index, raw.clone());
        }
    }
}

fn drain_gui_void(bag: &mut Bag, native: &impl filters::Native) -> bool {
    let pending = std::mem::take(&mut bag.pending_void);
    let changed = !pending.is_empty();
    for (index, raw) in pending {
        if bag.infinity() == 0
            && bag
                .items
                .get(index)
                .is_some_and(|slot| same_stack(slot, &Some(raw.clone())))
            && void_matches(bag, &raw, filters::VoidMode::Always, true, native)
        {
            bag.items[index] = None;
        }
    }
    changed
}

/// Only queued GUI changes may delete stacks already in storage.
pub fn filtered_void(bag: &mut Bag) -> bool {
    stacks::require()
        .ok()
        .is_some_and(|native| drain_gui_void(bag, &native))
}

fn debit(slot: &mut Stack, count: u32) -> Option<()> {
    let raw = slot.as_deref()?;
    let remaining = amount(raw)?.checked_sub(count)?;
    *slot = if remaining == 0 {
        None
    } else {
        Some(with_amount(raw, remaining)?)
    };
    Some(())
}

pub(super) fn insert(
    slots: &mut [Stack],
    raw: &[u8],
    max: impl Fn(&[u8]) -> Option<u32>,
) -> Option<()> {
    insert_matching(slots, raw, same_item, max)
}

fn storage_allows(raw: &[u8]) -> bool {
    item_id(raw).is_some_and(|id| storage_config::allows(&id, raw))
}

fn insert_matching(
    slots: &mut [Stack],
    raw: &[u8],
    matches: impl Fn(&[u8], &[u8]) -> bool,
    max: impl Fn(&[u8]) -> Option<u32>,
) -> Option<()> {
    if !safe_stack(raw) {
        return None;
    }
    insert_result(slots, raw, matches, max)
}

fn insert_result(
    slots: &mut [Stack],
    raw: &[u8],
    matches: impl Fn(&[u8], &[u8]) -> bool,
    max: impl Fn(&[u8]) -> Option<u32>,
) -> Option<()> {
    (insert_matching_remaining(slots, raw, matches, max)? == 0).then_some(())
}

fn insert_matching_remaining(
    slots: &mut [Stack],
    raw: &[u8],
    matches: impl Fn(&[u8], &[u8]) -> bool,
    max: impl Fn(&[u8]) -> Option<u32>,
) -> Option<u32> {
    grid_stack(raw).then_some(())?;
    distribute(slots, raw, matches, max)
}

fn distribute(
    slots: &mut [Stack],
    raw: &[u8],
    matches: impl Fn(&[u8], &[u8]) -> bool,
    max: impl Fn(&[u8]) -> Option<u32>,
) -> Option<u32> {
    let limit = max(raw)?;
    if limit == 0 {
        return None;
    }
    let mut remaining = amount(raw)?;
    let id = item_id(raw)?;
    for slot in slots.iter_mut().filter(|slot| {
        slot.as_deref()
            .is_some_and(|s| item_id(s).as_ref() == Some(&id) && matches(s, raw))
    }) {
        let existing = slot.as_deref()?;
        let current = amount(existing)?;
        let moved = remaining.min(limit.saturating_sub(current));
        if moved > 0 {
            *slot = Some(with_amount(existing, current + moved)?);
            remaining -= moved;
        }
        if remaining == 0 {
            return Some(0);
        }
    }
    for slot in slots.iter_mut().filter(|slot| slot.is_none()) {
        let moved = remaining.min(limit);
        *slot = Some(with_amount(raw, moved)?);
        remaining -= moved;
        if remaining == 0 {
            return Some(0);
        }
    }
    Some(remaining)
}

/// Exact debit plan plus outputs; apply to a clone, then publish only if every
/// remainder and product fits. The caller owns the store lock and persistence.
#[derive(Debug)]
struct Plan {
    debits: Vec<(usize, u32)>,
    outputs: Vec<Vec<u8>>,
}

impl Plan {
    fn apply(self, items: &[Stack], max: impl Fn(&[u8]) -> Option<u32>) -> Option<Vec<Stack>> {
        self.apply_matching(items, same_item, max)
    }

    fn apply_matching(
        self,
        items: &[Stack],
        matches: impl Fn(&[u8], &[u8]) -> bool,
        max: impl Fn(&[u8]) -> Option<u32>,
    ) -> Option<Vec<Stack>> {
        let mut next = items.to_vec();
        for (slot, count) in self.debits {
            if !safe_stack(next.get(slot)?.as_deref()?) {
                return None;
            }
            debit(next.get_mut(slot)?, count)?;
        }
        for output in self.outputs {
            if !storage_allows(&output) {
                return None;
            }
            insert_matching(&mut next, &output, &matches, &max)?;
        }
        Some(next)
    }
}

fn ordinary_recipe(recipe: &crafting::RecipeMatch) -> bool {
    ordinary_serializer(recipe) && safe_stack(&recipe.result)
}

fn ordinary_serializer(recipe: &crafting::RecipeMatch) -> bool {
    matches!(
        recipe.serializer.as_str(),
        "minecraft:crafting_shaped" | "minecraft:crafting_shapeless"
    )
}

fn compacting_definition(
    input: &[u8],
    advanced: bool,
    allow_non_reversible: bool,
    matches: &impl Fn(u8, &[Vec<u8>]) -> Vec<crafting::RecipeMatch>,
) -> Option<(u32, crafting::RecipeMatch)> {
    compacting_definition_with_shapes(
        input,
        advanced,
        allow_non_reversible,
        matches,
        COMPACTING_SHAPES.get_or_init(CompactingShapes::default),
    )
}

fn compacting_definition_with_shapes(
    input: &[u8],
    advanced: bool,
    allow_non_reversible: bool,
    matches: &impl Fn(u8, &[Vec<u8>]) -> Vec<crafting::RecipeMatch>,
    shapes: &CompactingShapes,
) -> Option<(u32, crafting::RecipeMatch)> {
    if !safe_stack(input) {
        return None;
    }
    let one = with_amount(input, 1)?;
    let id = item_id(input)?;
    // Java chooses a definition independently of available ingredients or space:
    // full shapes precede configured item-specific and general reversible shapes.
    let vanilla = ["111/111/111", "11/11"]
        .into_iter()
        .map(|shape| (shape, false));
    let configured = shapes.shapes(&id).map(|shape| (shape, true));
    for (shape, custom) in vanilla.chain(configured) {
        let Some((side, count, grid)) = shape_grid(shape, advanced, &one) else {
            continue;
        };
        let reversible = |recipe: &crafting::RecipeMatch| {
            with_amount(&recipe.result, 1).is_some_and(|result| {
                matches(1, &[result]).iter().any(|inverse| {
                    ordinary_recipe(inverse)
                        && same_item(&inverse.result, input)
                        && amount(&inverse.result) == Some(count)
                })
            })
        };
        let mut recipes = matches(side, &grid).into_iter().filter(ordinary_recipe);
        let Some(first) = recipes.next() else {
            continue;
        };
        let recipe = if reversible(&first) {
            first
        } else {
            recipes.find(reversible).unwrap_or(first)
        };
        if same_item(&recipe.result, input)
            || (!reversible(&recipe) && (!allow_non_reversible || custom))
            || (!custom && compacting_loop(input, with_amount(&recipe.result, 1)?, matches))
        {
            continue;
        }
        return Some((count, recipe));
    }
    None
}

fn compacting_resource_matches(native: &impl filters::Native, a: &[u8], b: &[u8]) -> bool {
    item_id(a).is_some_and(|id| item_id(b) == Some(id))
        && (same_item(a, b) || native.components(a, b, true, true) == Some(true))
}

fn compact_plan(
    items: &[Stack],
    slot: usize,
    count: u32,
    recipe: crafting::RecipeMatch,
    remainder: impl Fn(&[u8]) -> Option<Vec<u8>>,
    matches: impl Fn(&[u8], &[u8]) -> bool,
) -> Option<Plan> {
    let input = items.get(slot)?.as_deref()?;
    let one = with_amount(input, 1)?;
    let mut left = count;
    let mut debits = Vec::new();
    for (slot, stack) in items.iter().enumerate() {
        if let Some(raw) = stack.as_deref().filter(|raw| matches(raw, input)) {
            let take = left.min(amount(raw)?);
            debits.push((slot, take));
            left -= take;
            if left == 0 {
                break;
            }
        }
    }
    if left != 0 {
        return None;
    }
    let mut outputs = vec![recipe.result];
    if let Some(rest) = remainder(&one).filter(|raw| !raw.is_empty()) {
        outputs.extend(std::iter::repeat_n(rest, count as usize));
    }
    Some(Plan { debits, outputs })
}

fn compacting_loop(
    input: &[u8],
    result: Vec<u8>,
    matches: &impl Fn(u8, &[Vec<u8>]) -> Vec<crafting::RecipeMatch>,
) -> bool {
    let mut pending = vec![result];
    let mut visited: Vec<Vec<u8>> = Vec::new();
    while let Some(raw) = pending.pop() {
        if same_item(&raw, input) {
            return true;
        }
        if visited.iter().any(|old| same_item(old, &raw)) {
            continue;
        }
        if visited.len() >= 30 {
            return true;
        }
        for side in [2, 3] {
            if let Some(next) = matches(side, &vec![raw.clone(); usize::from(side * side)])
                .into_iter()
                .find(ordinary_recipe)
                .and_then(|recipe| with_amount(&recipe.result, 1))
            {
                pending.push(next);
            }
        }
        visited.push(raw);
    }
    false
}

fn compacting_filters(bag: &Bag, in_gui: bool) -> Vec<(bool, filters::Filter)> {
    bag.upgrades
        .iter()
        .flatten()
        .filter_map(|raw| {
            let (kind, advanced, _) = filters::kind(raw)?;
            if kind != filters::Kind::Compacting {
                return None;
            }
            let filter = filters::Filter::read(raw)?;
            (filter.enabled && (!in_gui || filter.compact_in_gui)).then_some((advanced, filter))
        })
        .collect()
}

fn compact_for_slot(
    bag: &Bag,
    slot: usize,
    policies: &[(bool, filters::Filter)],
    native: &impl filters::Native,
    matches: impl Fn(u8, &[Vec<u8>]) -> Vec<crafting::RecipeMatch>,
    remainder: impl Fn(&[u8]) -> Option<Vec<u8>>,
    max: impl Fn(&[u8]) -> Option<u32>,
) -> Option<Vec<Stack>> {
    let input = bag.items.get(slot)?.as_deref()?;
    // Core InventoryHandler.java:110 calls every insert response; a failed
    // transaction in CompactingUpgradeWrapper.java:93–134 must not block
    // the next installed upgrade.
    policies.iter().find_map(|(advanced, filter)| {
        if filter.matches(input, &bag.items, &bag.settings, native) != Some(true) {
            return None;
        }
        let (count, recipe) =
            compacting_definition(input, *advanced, filter.compact_non_reversible, &matches)?;
        compact_plan(&bag.items, slot, count, recipe, &remainder, |a, b| {
            compacting_resource_matches(native, a, b)
        })?
        .apply_matching(
            &bag.items,
            |a, b| compacting_resource_matches(native, a, b),
            &max,
        )
    })
}

fn compacting_recipes(
    craft: crafting::Crafting,
    world: World<'_>,
    side: u8,
    grid: &[Vec<u8>],
) -> Vec<crafting::RecipeMatch> {
    craft
        .enumerate_recipes(world, side, side, grid, crafting::MAX_CRAFTING_CHOICES)
        .map(|choices| choices.matches)
        .unwrap_or_else(|| {
            craft
                .match_recipe(world, side, side, grid)
                .into_iter()
                .collect()
        })
}

pub(super) fn can_compact(
    world: World<'_>,
    raw: &[u8],
    advanced: bool,
    non_reversible: bool,
) -> bool {
    crafting::require().ok().is_some_and(|craft| {
        compacting_definition(raw, advanced, non_reversible, &|side, grid| {
            compacting_recipes(craft, world, side, grid)
        })
        .is_some()
    })
}

fn queue_compact(bag: &mut Bag, slot: usize, gui: bool) {
    bag.pending_compact
        .entry(slot)
        .and_modify(|old| *old &= gui)
        .or_insert(gui);
}

fn grew(old: &Stack, new: &Stack) -> bool {
    new.as_deref().is_some_and(|new| {
        old.as_deref()
            .is_none_or(|old| !same_item(old, new) || amount(new) > amount(old))
    })
}

pub(super) fn has_insert_compaction(bag: &Bag) -> bool {
    bag.upgrades
        .iter()
        .flatten()
        .any(|raw| filters::kind(raw).is_some_and(|(kind, _, _)| kind == filters::Kind::Compacting))
}

pub(super) fn schedule_insert_compaction(bag: &mut Bag, before: &[Stack]) {
    if compacting_filters(bag, false).is_empty() {
        return;
    }
    for i in 0..bag.items.len().min(before.len()) {
        if grew(&before[i], &bag.items[i]) {
            queue_compact(bag, i, false);
        }
    }
}

pub(super) fn schedule_gui_compaction(
    world: World<'_>,
    bag: &mut Bag,
    page: u8,
    before: &[Stack],
    after: &[Stack],
) {
    if compacting_filters(bag, false).is_empty() {
        return;
    }
    let start = usize::from(if page == PAGE { 0 } else { page }) * PAGE_SIZE;
    if !compacting_filters(bag, true).is_empty() {
        for (i, (old, new)) in before.iter().zip(after).enumerate() {
            if !same_stack(old, new) {
                queue_compact(bag, start + i, true);
            }
        }
    }
    let mut previous = bag.items.clone();
    if let Some(slots) = previous.get_mut(start..start + before.len()) {
        slots.clone_from_slice(before);
        schedule_extraction_compaction(world, bag, &previous);
    }
}

fn extracted_compacting_output(before: &[Stack], after: &[Stack], output: &[u8]) -> bool {
    let Some(output_id) = item_id(output) else {
        return false;
    };
    before.iter().zip(after).any(|(old, new)| {
        grew(new, old) && old.as_deref().and_then(item_id).as_ref() == Some(&output_id)
    })
}

// A full source slot that could not insert its output is retried when that
// output is extracted, even when ordinary GUI compaction is disabled.
pub(super) fn schedule_extraction_compaction(world: World<'_>, bag: &mut Bag, before: &[Stack]) {
    let policies = compacting_filters(bag, false);
    if policies.is_empty()
        || !before
            .iter()
            .zip(&bag.items)
            .any(|(old, new)| grew(new, old))
    {
        return;
    }
    let (Ok(craft), Ok(native)) = (crafting::require(), stacks::require()) else {
        return;
    };
    let lookup = |side, grid: &[Vec<u8>]| compacting_recipes(craft, world, side, grid);
    let base = stack_effects::base_limit(&bag.upgrades);
    let max = |raw: &[u8]| {
        Some(stack_effects::limit(
            &item_id(raw)?,
            native.info(raw)?.max_count,
            base,
        ))
    };
    for slot in 0..bag.items.len() {
        let Some(raw) = bag.items[slot].as_deref() else {
            continue;
        };
        if amount(raw) < max(raw) || max(raw).is_none() {
            continue;
        }
        let retry = policies.iter().any(|(advanced, filter)| {
            if filter.matches(raw, &bag.items, &bag.settings, &native) != Some(true) {
                return false;
            }
            compacting_definition(raw, *advanced, filter.compact_non_reversible, &lookup)
                .is_some_and(|(count, recipe)| {
                    extracted_compacting_output(before, &bag.items, &recipe.result)
                        && compact_plan(
                            before,
                            slot,
                            count,
                            recipe,
                            |raw| craft.remainder(raw),
                            |a, b| compacting_resource_matches(&native, a, b),
                        )
                        .is_some_and(|plan| {
                            plan.apply_matching(
                                before,
                                |a, b| compacting_resource_matches(&native, a, b),
                                max,
                            )
                            .is_none()
                        })
                })
        });
        if retry {
            queue_compact(bag, slot, false);
        }
    }
}

/// Drain only slots queued by inventory changes, including new outputs.
/// Unrelated pre-existing contents are never scanned for compaction on open.
pub fn automatic_compaction(world: World<'_>, bag: &mut Bag) -> bool {
    if bag.pending_compact.is_empty() {
        return false;
    }
    let (Ok(craft), Ok(stacks)) = (crafting::require(), stacks::require()) else {
        return false;
    };
    let lookup = |side, grid: &[Vec<u8>]| compacting_recipes(craft, world, side, grid);
    let remainder = |raw: &[u8]| craft.remainder(raw);
    let base = stack_effects::base_limit(&bag.upgrades);
    let max = |raw: &[u8]| {
        Some(stack_effects::limit(
            &item_id(raw)?,
            stacks.info(raw)?.max_count,
            base,
        ))
    };
    let mut changed = false;
    for _ in 0..64 {
        let Some((slot, gui)) = bag.pending_compact.pop_first() else {
            break;
        };
        changed = true;
        if bag.infinity() != 0 {
            continue;
        }
        let policies = compacting_filters(bag, gui);
        let Some(next) = compact_for_slot(bag, slot, &policies, &stacks, lookup, remainder, max)
        else {
            continue;
        };
        let before = std::mem::replace(&mut bag.items, next);
        schedule_insert_compaction(bag, &before);
        // Repeat the original definition until there are insufficient items.
        if bag
            .items
            .get(slot)
            .and_then(Option::as_deref)
            .is_some_and(|raw| {
                before[slot]
                    .as_deref()
                    .is_some_and(|old| compacting_resource_matches(&stacks, raw, old))
            })
        {
            queue_compact(bag, slot, gui);
        } else if let Some(raw) = before[slot].as_deref()
            && let Some(other) = bag.items.iter().position(|item| {
                item.as_deref()
                    .is_some_and(|item| compacting_resource_matches(&stacks, item, raw))
            })
        {
            queue_compact(bag, other, gui);
        }
    }
    changed
}

fn craft_plan(
    items: &[Stack],
    matches: impl FnOnce(&[Vec<u8>]) -> Option<crafting::RecipeMatch>,
    remainder: impl Fn(&[u8]) -> Option<Vec<u8>>,
) -> Option<Plan> {
    let mut grid = Vec::new();
    let mut debits = Vec::new();
    let mut outputs = Vec::new();
    for (slot, stack) in items.get(..9)?.iter().enumerate() {
        if let Some(raw) = stack {
            if !safe_stack(raw) {
                return None;
            }
            let one = with_amount(raw, 1)?;
            if let Some(rest) = remainder(&one).filter(|raw| !raw.is_empty()) {
                outputs.push(rest);
            }
            grid.push(one);
            debits.push((slot, 1));
        } else {
            grid.push(Vec::new());
        }
    }
    if debits.is_empty() {
        return None;
    }
    let recipe = matches(&grid)?;
    if !ordinary_recipe(&recipe) {
        return None;
    }
    outputs.push(recipe.result);
    Some(Plan { debits, outputs })
}

fn validate_operation(bag: &Bag, op: Operation, expected: &[Stack]) -> Result<(), &'static str> {
    if !op.enabled(bag) || !bag.valid() {
        return Err("Required processing upgrade is missing.");
    }
    if bag.items.get(..expected.len()).is_none_or(|current| {
        current.len() != expected.len()
            || current.iter().zip(expected).any(|(a, b)| !same_stack(a, b))
    }) {
        return Err("Processing slots changed. Reopen the backpack.");
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Cooking {
    fuel: u32,
    job: Option<CookJob>,
    experience: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct CookJob {
    result: Vec<u8>,
    remaining: u32,
    experience: f32,
}

impl Cooking {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
}

pub(super) fn cooking_upgrade(bag: &Bag) -> Option<(crafting::CookingKind, bool)> {
    use crafting::CookingKind::{Blasting, Smelting, Smoking};
    bag.upgrades.iter().flatten().find_map(|raw| {
        Some(match single_item_id(raw)?.strip_prefix(NS)? {
            "smelting_upgrade" => (Smelting, false),
            "auto_smelting_upgrade" => (Smelting, true),
            "smoking_upgrade" => (Smoking, false),
            "auto_smoking_upgrade" => (Smoking, true),
            "blasting_upgrade" => (Blasting, false),
            "auto_blasting_upgrade" => (Blasting, true),
            _ => return None,
        })
    })
}

pub(super) fn native_cooking_view(bag: &Bag) -> bool {
    stack_effects::base_limit(&bag.upgrades) == 64 && cooking_upgrade(bag).is_some()
}

pub(super) fn fits_native(raw: &[u8], stacks: ItemStacks) -> bool {
    amount(raw)
        .zip(with_amount(raw, 1).and_then(|template| stacks.info(&template)))
        .is_some_and(|(count, info)| count <= info.max_count)
}

pub fn same_cooking_upgrade(old: &Bag, new: &[Stack]) -> bool {
    let mut trial = old.clone();
    trial.upgrades.clone_from_slice(new);
    cooking_upgrade(old) == cooking_upgrade(&trial)
}

fn cooking_start(world: World<'_>, bag: &mut Bag, automatic: bool) -> bool {
    let (Ok(craft), Ok(stacks)) = (crafting::require(), stacks::require()) else {
        return false;
    };
    start_cooking_with(
        bag,
        automatic,
        |kind, raw| craft.cooking_recipe(world, kind, raw),
        |kind, raw| craft.cooking_fuel(kind, raw),
        |raw| stacks.info(raw).map(|i| i.max_count),
    )
}

fn start_cooking_with(
    bag: &mut Bag,
    automatic: bool,
    recipe: impl Fn(crafting::CookingKind, &[u8]) -> Option<crafting::CookingRecipe>,
    fuel_lookup: impl Fn(crafting::CookingKind, &[u8]) -> Option<(u32, Vec<u8>)>,
    max: impl Fn(&[u8]) -> Option<u32>,
) -> bool {
    let Some((kind, auto)) = cooking_upgrade(bag) else {
        return false;
    };
    if bag.cooking.busy() || bag.infinity() != 0 || automatic && !auto {
        return false;
    }
    let candidates = if automatic { bag.items.len() } else { 1 };
    for input_slot in 0..candidates {
        let Some(input) = bag
            .items
            .get(input_slot)
            .and_then(Option::as_deref)
            .filter(|raw| workstation_vanilla_stack(raw))
        else {
            continue;
        };
        let Some(one) = with_amount(input, 1) else {
            continue;
        };
        let Some(recipe) = recipe(kind, &one).filter(|recipe| safe_stack(&recipe.result)) else {
            continue;
        };
        let mut fuel = bag.cooking.fuel;
        let mut debits = vec![(input_slot, 1)];
        let mut outputs = Vec::new();
        for (slot, raw) in bag.items.iter().enumerate() {
            if fuel >= recipe.ticks {
                break;
            }
            if slot == input_slot || !automatic && slot != 1 {
                continue;
            }
            let Some(raw) = raw.as_deref().filter(|raw| workstation_vanilla_stack(raw)) else {
                continue;
            };
            let Some(one) = with_amount(raw, 1) else {
                continue;
            };
            let Some((burn, remainder)) = fuel_lookup(kind, &one).filter(|(burn, _)| *burn != 0)
            else {
                continue;
            };
            let Some(count) = amount(raw) else { continue };
            let take = count.min((recipe.ticks - fuel).div_ceil(burn));
            fuel = fuel.saturating_add(take.saturating_mul(burn));
            debits.push((slot, take));
            if !remainder.is_empty() {
                outputs.extend(std::iter::repeat_n(remainder, take as usize));
            }
        }
        if fuel < recipe.ticks {
            continue;
        }
        let Some(next) = (Plan { debits, outputs }).apply(&bag.items, &max) else {
            continue;
        };
        // Reserve the complete input and native fuel budget in the same saved
        // record; a blocked output stays in the job until there is room.
        bag.items = next;
        bag.cooking.fuel = fuel - recipe.ticks;
        bag.cooking.job = Some(CookJob {
            result: recipe.result,
            remaining: recipe.ticks,
            experience: recipe.experience,
        });
        return true;
    }
    false
}

/// Advance only while carried and loaded. Returns whether a durable save is
/// necessary and the whole experience points earned by a completed result.
pub fn cooking_tick(_world: World<'_>, bag: &mut Bag, ticks: u32) -> (bool, u32) {
    if bag.cooking.job.is_none() {
        return (burn_idle_fuel(&mut bag.cooking, ticks), 0);
    }
    let Ok(stacks) = stacks::require() else {
        return (false, 0);
    };
    advance_cooking(bag, ticks, |raw| stacks.info(raw).map(|i| i.max_count))
}

fn burn_idle_fuel(cooking: &mut Cooking, ticks: u32) -> bool {
    let old = cooking.fuel;
    cooking.fuel = old.saturating_sub(ticks);
    old != cooking.fuel
}

fn advance_cooking(bag: &mut Bag, ticks: u32, max: impl Fn(&[u8]) -> Option<u32>) -> (bool, u32) {
    let Some(job) = bag.cooking.job.as_mut() else {
        return (false, 0);
    };
    let old = job.remaining;
    job.remaining = old.saturating_sub(ticks);
    if job.remaining != 0 {
        return (true, 0);
    }
    let excess = ticks.saturating_sub(old);
    let mut items = bag.items.clone();
    if !storage_allows(&job.result) || insert(&mut items, &job.result, max).is_none() {
        let burned = burn_idle_fuel(&mut bag.cooking, excess);
        return (old != 0 || burned, 0);
    }
    bag.items = items;
    bag.cooking.experience += job.experience;
    let xp = bag.cooking.experience.floor() as u32;
    bag.cooking.experience -= xp as f32;
    bag.cooking.job = None;
    burn_idle_fuel(&mut bag.cooking, excess);
    (true, xp)
}

pub(super) fn execute_anvil(
    player: moddedmc_api::Player<'_>,
    bag: &mut Bag,
    output: &mut RecipeOutput<'_>,
    index: usize,
    expected: &Stack,
    preview: &crafting::AnvilResult,
    admin: bool,
) -> Result<(), &'static str> {
    let raw = bag
        .upgrades
        .get(index)
        .filter(|raw| same_stack(raw, expected))
        .and_then(Option::as_deref)
        .ok_or("Anvil upgrade changed. Reopen the backpack.")?;
    let state = Anvil::decode(raw).ok_or("Anvil upgrade is unavailable.")?;
    let result = state
        .preview(player)
        .filter(|result| {
            result.levels == preview.levels
                && result.base_count == preview.base_count
                && result.addition_count == preview.addition_count
                && same_stack(&Some(result.result.clone()), &Some(preview.result.clone()))
        })
        .ok_or("Anvil result changed. Reopen the backpack.")?;
    let replacement = state
        .apply_inputs(&result)
        .and_then(|next| next.encode(raw))
        .ok_or("Anvil input or rename changed.")?;
    let stacks = stacks::require().map_err(|_| "Native stack service unavailable.")?;
    let storage = RecipeStorage {
        payout: RecipePayout::Anvil,
        ..RecipeStorage::for_bag(bag, admin)
    };
    output
        .insert(storage, &mut bag.items, &result.result, stacks)
        .ok_or("Anvil result does not fit in its destination.")?;
    bag.upgrades[index] = Some(replacement);
    Ok(())
}

pub fn execute(
    world: World<'_>,
    bag: &mut Bag,
    op: Operation,
    expected: &[Stack],
) -> Result<(), &'static str> {
    validate_operation(bag, op, expected)?;
    if op == Operation::Cook {
        return cooking_start(world, bag, false)
            .then_some(())
            .ok_or("Cooking needs a valid input, enough native fuel, and an idle upgrade.");
    }
    if op == Operation::VoidFilter {
        let template = match bag.items.first().and_then(Option::as_deref) {
            None => None,
            Some(raw) if safe_stack(raw) => with_amount(raw, 1),
            Some(_) => return Err("This item cannot be used as a void filter."),
        };
        let upgrade = bag
            .upgrades
            .iter_mut()
            .flatten()
            .find(|upgrade| {
                filters::kind(upgrade).is_some_and(|(kind, _, _)| kind == filters::Kind::Void)
            })
            .ok_or("Void upgrade unavailable.")?;
        let mut filter = filters::Filter::read(upgrade).ok_or("Invalid void filter.")?;
        if !filter.set_template(0, template.as_deref()) {
            return Err("Invalid or duplicate void filter.");
        }
        *upgrade = filter.write(upgrade).ok_or("Could not save void filter.")?;
        bag.void_filter = None;
        return Ok(());
    }
    let craft = crafting::require().map_err(|_| "Native recipe service unavailable.")?;
    let stacks: ItemStacks = stacks::require().map_err(|_| "Native stack service unavailable.")?;
    let max = |raw: &[u8]| stacks.info(raw).map(|i| i.max_count);
    let remainder = |raw: &[u8]| craft.remainder(raw);
    let plan = match op {
        Operation::Craft => craft_plan(
            &bag.items,
            |grid| craft.match_recipe(world, 3, 3, grid),
            remainder,
        ),
        Operation::Stonecut => (|| {
            let one = with_amount(bag.items.first()?.as_deref()?, 1)?;
            if !safe_stack(&one) {
                return None;
            }
            let mut results = craft.stonecutting_results(world, &one, 2)?;
            if results.len() != 1 {
                return None;
            }
            Some(Plan {
                debits: vec![(0, 1)],
                outputs: vec![results.pop()?],
            })
        })(),
        Operation::Smith => return Err("Open the dedicated smithing upgrade tab."),
        Operation::VoidFilter | Operation::Anvil | Operation::Cook => unreachable!(),
    }
    .ok_or("No supported recipe for these inputs (stonecutting needs one unambiguous result).")?;
    bag.items = plan
        .apply(&bag.items, max)
        .ok_or("Processing output or remainder does not fit.")?;
    Ok(())
}
