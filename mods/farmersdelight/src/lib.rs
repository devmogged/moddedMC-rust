//! Farmer's Delight 1.3.4 crops, food, ingredients and storage crates.
//! Source: ModBlocks and ModItems in vectorwing/FarmersDelight branch 1.21.

mod advancements;
mod animal_food;
mod baking;
mod board;
mod cabinet;
mod canvas_signs;
mod comfort;
mod config;
mod cooking;
mod cookware;
mod crops;
mod cutting;
mod decor;
mod drinks;
mod feasts;
mod food_tooltips;
mod food_values;
mod knives;
mod loot;
mod nourishment;
mod pies;
mod pot;
mod pot_unpack;
mod prepared_foods;
mod release_item_maps;
mod rope_fence;
mod rotten_tomato;
mod safety_net;
mod skillet;
mod soil;
mod soup;
mod stove;
mod tatami;
mod trades;
mod wild;
mod wild_generation;

use std::{collections::HashMap, sync::OnceLock};

use fastnbt::Value;

use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    content::{self, Block, Content, ContentEvent, Placement, State, World},
    item_input::{self, Offer, Take},
    items::{self, Item, ItemDefaults, Items},
};

const HORIZONTAL_FACINGS: [&str; 4] = ["north", "east", "south", "west"];

fn horizontal_index(yaw: f32) -> usize {
    ((yaw / 90.0 + 0.5).floor() as i32).rem_euclid(4) as usize
}

static CONTENT: OnceLock<Content> = OnceLock::new();
static ITEMS: OnceLock<Items> = OnceLock::new();
static ITEM_DEFAULTS: OnceLock<ItemDefaults> = OnceLock::new();

fn place_block(context: Placement<'_>) -> Option<u32> {
    let name = CONTENT.get()?.describe_state(context.state)?;
    match name.split('[').next()? {
        board::ID => board::place(context),
        safety_net::ID => safety_net::place(context),
        pot::ID => pot::place(context),
        skillet::ID => skillet::place(context),
        stove::ID => stove::place(context),
        crops::ropes::ID => crops::ropes::place(context),
        rope_fence::FENCE | rope_fence::GATE => rope_fence::place(context),
        decor::RICE => decor::place_rice(context),
        decor::STRAW => decor::place_straw(context),
        id if pies::IDS.contains(&id) => pies::place(context),
        id if feasts::IDS.contains(&id) => feasts::place(context),
        wild::RICE => wild::place_rice(context),
        id if cabinet::IDS.contains(&id) => cabinet::place(context),
        id if cabinet::basket::IDS.contains(&id) => cabinet::basket::place(context),
        id if tatami::IDS.contains(&id) => tatami::place(context),
        _ => soil::place(context),
    }
}

fn can_survive(world: World<'_>, pos: moddedmc_api::Pos, state: u32) -> bool {
    soil::can_survive(world, pos, state)
        .or_else(|| pies::can_survive(world, pos, state))
        .or_else(|| feasts::can_survive(world, pos, state))
        .or_else(|| tatami::can_survive(world, pos, state))
        .or_else(|| wild::can_survive(world, pos, state))
        .unwrap_or_else(|| board::can_survive(world, pos, state))
}

fn replaced(world: World<'_>, event: &ContentEvent) {
    board::replaced(world, event);
    pot::replaced(world, event);
    skillet::replaced(world, event);
    stove::replaced(world, event);
    cabinet::replaced(world, event);
}

fn comparator(world: World<'_>, pos: moddedmc_api::Pos, state: u32) -> u8 {
    pot::comparator(world, pos, state)
        .or_else(|| cabinet::comparator(world, pos, state))
        .or_else(|| soil::comparator(state))
        .or_else(|| pies::comparator(state))
        .or_else(|| feasts::comparator(state))
        .unwrap_or_else(|| board::comparator(world, pos, state))
}

fn receive(offer: Offer<'_>) -> u32 {
    let state = CONTENT
        .get()
        .and_then(|content| content.describe_state(offer.state));
    match state.as_deref().and_then(|state| state.split('[').next()) {
        Some(pot::ID) => pot::receive(offer),
        Some(board::ID) => board::receive(offer),
        _ => cabinet::receive(offer, None).unwrap_or_default(),
    }
}

fn extract(take: Take<'_>) -> Option<Vec<u8>> {
    let state = CONTENT.get()?.describe_state(take.state)?;
    match state.split('[').next()? {
        pot::ID => pot::extract(take),
        board::ID => board::extract(take),
        _ => cabinet::extract(take, None),
    }
}

const STORAGE_BLOCKS: [(&str, &str, &str); 7] = [
    ("carrot_crate", "Carrot Crate", "minecraft:oak_planks"),
    ("potato_crate", "Potato Crate", "minecraft:oak_planks"),
    ("beetroot_crate", "Beetroot Crate", "minecraft:oak_planks"),
    ("cabbage_crate", "Cabbage Crate", "minecraft:oak_planks"),
    ("tomato_crate", "Tomato Crate", "minecraft:oak_planks"),
    ("onion_crate", "Onion Crate", "minecraft:oak_planks"),
    ("rice_bag", "Rice Bag", "minecraft:white_wool"),
];

const INGREDIENTS: [(&str, &str); 6] = [
    ("straw", "Straw"),
    ("canvas", "Canvas"),
    ("tree_bark", "Tree Bark"),
    ("rice_panicle", "Rice Panicle"),
    ("cabbage_seeds", "Cabbage Seeds"),
    ("tomato_seeds", "Tomato Seeds"),
];

fn consume_effect(effect: &food_values::Effect) -> Result<Value, RegistrationError> {
    let id = match effect.id.as_str() {
        "minecraft:confusion" => "minecraft:nausea",
        "minecraft:movement_speed" => "minecraft:speed",
        id => id,
    };
    let duration =
        i32::try_from(effect.duration_ticks).map_err(|_| RegistrationError::InvalidDefinition)?;
    let amplifier =
        i32::try_from(effect.amplifier).map_err(|_| RegistrationError::InvalidDefinition)?;
    let show_particles = effect.show_particles.unwrap_or(true);
    let status = Value::Compound(HashMap::from([
        ("id".into(), Value::String(id.into())),
        ("duration".into(), Value::Int(duration)),
        ("amplifier".into(), Value::Int(amplifier)),
        (
            "ambient".into(),
            Value::Byte(i8::from(effect.ambient.unwrap_or(false))),
        ),
        (
            "show_particles".into(),
            Value::Byte(i8::from(show_particles)),
        ),
        ("show_icon".into(), Value::Byte(i8::from(show_particles))),
    ]));
    Ok(Value::Compound(HashMap::from([
        ("type".into(), Value::String("apply_effects".into())),
        ("probability".into(), Value::Float(effect.chance)),
        ("effects".into(), Value::List(vec![status])),
    ])))
}

fn food_components(
    profile: &food_values::FoodProfile,
    container: Option<(&str, i32)>,
) -> Result<Value, RegistrationError> {
    let drink = matches!(profile.name.as_str(), "APPLE_CIDER" | "BONE_BROTH");
    let consume_seconds = profile
        .consume_seconds
        .unwrap_or(if profile.fast == Some(true) { 0.8 } else { 1.6 });
    let mut consumable = HashMap::from([
        ("consume_seconds".into(), Value::Float(consume_seconds)),
        (
            "animation".into(),
            Value::String(if drink { "drink" } else { "eat" }.into()),
        ),
        (
            "has_consume_particles".into(),
            Value::Byte(i8::from(!drink)),
        ),
    ]);
    if drink {
        consumable.insert(
            "sound".into(),
            Value::String("minecraft:entity.generic.drink".into()),
        );
    }
    let effects = profile
        .effects
        .iter()
        .map(consume_effect)
        .collect::<Result<Vec<_>, _>>()?;
    if !effects.is_empty() {
        consumable.insert("on_consume_effects".into(), Value::List(effects));
    }
    let mut components =
        HashMap::from([("minecraft:consumable".into(), Value::Compound(consumable))]);
    if let Some(nutrition) = profile.nutrition
        && let Some(saturation) = profile.saturation.or_else(|| {
            profile
                .saturation_modifier
                .map(|modifier| nutrition as f32 * modifier * 2.0)
        })
    {
        components.insert(
            "minecraft:food".into(),
            Value::Compound(HashMap::from([
                ("nutrition".into(), Value::Int(nutrition)),
                ("saturation".into(), Value::Float(saturation)),
                (
                    "can_always_eat".into(),
                    Value::Byte(i8::from(profile.always_edible == Some(true))),
                ),
            ])),
        );
    }
    if let Some((container, limit)) = container {
        components.insert("minecraft:max_stack_size".into(), Value::Int(limit));
        components.insert(
            "minecraft:use_remainder".into(),
            Value::Compound(HashMap::from([
                ("id".into(), Value::String(container.into())),
                ("count".into(), Value::Int(1)),
            ])),
        );
    }
    Ok(Value::Compound(components))
}

fn register_food(
    defaults: ItemDefaults,
    registry: &mut Registry<'_>,
    name: &str,
    display_name: &str,
    profile_name: &str,
    container: Option<(&str, i32)>,
) -> Result<(), RegistrationError> {
    let profile = food_values::profile(profile_name).ok_or(RegistrationError::InvalidDefinition)?;
    let carrier = "minecraft:paper";
    let mut components = food_components(profile, container)?;
    // CommonSetup.registerItemSetAdditions adds one villager food point for
    // these three crops, independent of the player's food component.
    if matches!(name, "cabbage" | "tomato" | "onion") {
        let Value::Compound(fields) = &mut components else {
            return Err(RegistrationError::InvalidDefinition);
        };
        fields.insert(
            "minecraft:villager_food".into(),
            fastnbt::nbt!({"nutrition": 1i32}),
        );
    }
    food_tooltips::food(&mut components, profile);
    let stack = Value::Compound(HashMap::from([
        ("id".into(), Value::String(carrier.into())),
        ("components".into(), components),
    ]));
    let nbt = fastnbt::to_bytes(&stack).map_err(|_| RegistrationError::InvalidDefinition)?;
    let id = format!("farmersdelight:{name}");
    defaults
        .add_item(
            registry,
            &Item {
                id: &id,
                display_name,
                carrier,
                model: &format!("farmersdelight:item/{name}"),
            },
            &nbt,
        )
        .inspect_err(|err| {
            moddedmc_api::error(&format!(
                "Farmer's Delight could not register {name}: {err:?}"
            ))
        })?;
    if let Some((container, _)) = container {
        ITEMS
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .crafting_remainder(registry, &id, container)?;
    }
    Ok(())
}

struct FarmersDelight;

impl Mod for FarmersDelight {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let content = content::require()?;
        let _ = CONTENT.set(content);
        let items = items::require()?;
        items.require_crafting_remainder()?;
        let _ = ITEMS.set(items);
        let _ = ITEM_DEFAULTS.set(items::require_defaults()?);
        release_item_maps::start()?;
        knives::start()?;
        crops::start(content)?;
        rope_fence::start(content)?;
        safety_net::start()?;
        board::start(content)?;
        cabinet::start()?;
        canvas_signs::start(content)?;
        cabinet::basket::start(content)?;
        loot::start()?;
        comfort::start()?;
        feasts::start()?;
        pies::start(content)?;
        animal_food::start()?;
        pot::start()?;
        skillet::start()?;
        soil::start(content)?;
        wild::start(content)?;
        wild_generation::start()?;
        stove::start(content)?;
        decor::start()?;
        tatami::start()?;
        drinks::start()?;
        nourishment::start()?;
        soup::start()?;
        baking::start()?;
        trades::start()?;
        rotten_tomato::start()?;
        advancements::start()?;
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        config::load()?;
        config::configure_pack(registry)?;
        let content = CONTENT.get().ok_or(RegistrationError::InvalidDefinition)?;
        let items = ITEMS.get().ok_or(RegistrationError::InvalidDefinition)?;
        let defaults = *ITEM_DEFAULTS
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?;
        for (name, display_name) in INGREDIENTS {
            let id = format!("farmersdelight:{name}");
            let model = format!("farmersdelight:item/{name}");
            let item = Item {
                id: &id,
                display_name,
                carrier: "minecraft:iron_ingot",
                model: &model,
            };
            if let Some(bytes) = release_item_maps::item_fuel_defaults(&id, item.carrier)? {
                defaults.add_item(registry, &item, &bytes)?;
            } else {
                items.add_item(registry, &item)?;
            }
        }
        for (name, display_name, profile) in [
            ("cabbage", "Cabbage", "CABBAGE"),
            ("tomato", "Tomato", "TOMATO"),
            ("onion", "Onion", "ONION"),
            ("fried_egg", "Fried Egg", "FRIED_EGG"),
            ("egg_sandwich", "Egg Sandwich", "EGG_SANDWICH"),
            ("honey_cookie", "Honey Cookie", "COOKIES"),
            ("melon_popsicle", "Melon Popsicle", "POPSICLE"),
            ("sweet_berry_cookie", "Sweet Berry Cookie", "COOKIES"),
            ("pie_crust", "Pie Crust", "PIE_CRUST"),
            ("pumpkin_slice", "Pumpkin Slice", "PUMPKIN_SLICE"),
            ("cabbage_leaf", "Cabbage Leaf", "CABBAGE_LEAF"),
            ("minced_beef", "Minced Beef", "MINCED_BEEF"),
            ("beef_patty", "Beef Patty", "BEEF_PATTY"),
            ("chicken_cuts", "Raw Chicken Cuts", "CHICKEN_CUTS"),
            (
                "cooked_chicken_cuts",
                "Cooked Chicken Cuts",
                "COOKED_CHICKEN_CUTS",
            ),
            ("bacon", "Raw Bacon", "BACON"),
            ("cooked_bacon", "Cooked Bacon", "COOKED_BACON"),
            ("cod_slice", "Raw Cod Slice", "COD_SLICE"),
            ("cooked_cod_slice", "Cooked Cod Slice", "COOKED_COD_SLICE"),
            ("salmon_slice", "Raw Salmon Slice", "SALMON_SLICE"),
            (
                "cooked_salmon_slice",
                "Cooked Salmon Slice",
                "COOKED_SALMON_SLICE",
            ),
            ("mutton_chops", "Raw Mutton Chops", "MUTTON_CHOPS"),
            (
                "cooked_mutton_chops",
                "Cooked Mutton Chops",
                "COOKED_MUTTON_CHOPS",
            ),
            ("ham", "Ham", "HAM"),
            ("smoked_ham", "Smoked Ham", "SMOKED_HAM"),
            ("raw_pasta", "Raw Pasta", "RAW_PASTA"),
            ("cake_slice", "Slice of Cake", "CAKE_SLICE"),
            ("apple_pie_slice", "Slice of Apple Pie", "PIE_SLICE"),
            (
                "sweet_berry_cheesecake_slice",
                "Slice of Sweet Berry Cheesecake",
                "PIE_SLICE",
            ),
            ("chocolate_pie_slice", "Slice of Chocolate Pie", "PIE_SLICE"),
            ("pumpkin_pie_slice", "Slice of Pumpkin Pie", "PIE_SLICE"),
            ("kelp_roll_slice", "Kelp Roll Slice", "KELP_ROLL_SLICE"),
        ] {
            register_food(defaults, registry, name, display_name, profile, None)?;
        }
        register_food(
            defaults,
            registry,
            "nether_salad",
            "Nether Salad",
            "NETHER_SALAD",
            Some(("minecraft:bowl", 16)),
        )?;
        cooking::register_foods(defaults, registry)?;
        prepared_foods::register(defaults, registry)?;
        animal_food::register(defaults, registry)?;
        for (name, display_name, physical) in STORAGE_BLOCKS {
            let id = format!("farmersdelight:{name}");
            let model = format!("farmersdelight:block/{name}");
            let item_model = format!("farmersdelight:item/{name}");
            content.add_block(
                registry,
                &Block {
                    id: &id,
                    display_name,
                    entity: "",
                    item_model: &item_model,
                    states: &[State {
                        properties: "",
                        physical,
                        model: &model,
                        rotating_model: "",
                        x: 0,
                        y: 0,
                        orientation: [0.0, 0.0, 0.0, 1.0],
                        shape: &[],
                    }],
                },
                None,
            )?;
        }
        knives::register(defaults, registry)?;
        drinks::register(defaults, registry)?;
        nourishment::register(registry)?;
        soup::register(registry)?;
        baking::register(registry)?;
        board::register(*content, registry)?;
        board::publish(registry)?;
        cookware::publish(registry)?;
        pot_unpack::publish(registry)?;
        cabinet::register(*content, registry)?;
        canvas_signs::register(registry)?;
        cabinet::basket::register(*content, registry)?;
        loot::register(registry)?;
        comfort::register(registry)?;
        feasts::register(*content, registry)?;
        pies::register(*content, registry)?;
        pot::register(*content, registry)?;
        pot::publish_heat(registry)?;
        skillet::register(*content, registry)?;
        soil::register(*content, registry)?;
        wild::register(*content, registry)?;
        wild_generation::register(registry)?;
        stove::register(*content, registry)?;
        content.on_replaced(registry, replaced)?;
        content.on_can_survive(registry, can_survive)?;
        let automation = item_input::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        let storage: Vec<_> = cabinet::IDS
            .into_iter()
            .chain(cabinet::basket::IDS)
            .collect();
        let mut inputs: Vec<_> = [board::ID, pot::ID]
            .into_iter()
            .chain(storage.iter().copied())
            .collect();
        automation.register(registry, &inputs, receive)?;
        inputs.push(soil::COMPOST);
        inputs.extend(pies::IDS);
        inputs.extend(feasts::IDS);
        content.on_comparator_output(registry, &inputs, comparator)?;
        let outputs = [(board::ID, 1), (pot::ID, 9)]
            .into_iter()
            .chain(cabinet::IDS.map(|id| (id, 27)))
            .chain(cabinet::basket::IDS.map(|id| (id, 27)));
        automation.register_outputs(registry, outputs, extract)?;
        automation.register_hopper_transfer(registry, &storage, |request| {
            request.dispatch(
                |offer, transfer| cabinet::receive(offer, transfer).unwrap_or_default(),
                cabinet::extract,
            )
        })?;
        crops::register(*content, registry)?;
        rope_fence::register(*content, registry)?;
        decor::register(*content, registry)?;
        tatami::register(*content, registry)?;
        safety_net::register(*content, registry)?;
        trades::register(registry)?;
        rotten_tomato::register(registry)?;
        release_item_maps::register(registry)?;
        advancements::register(registry)
    }
}

moddedmc_api::export_mod!(FarmersDelight);

#[cfg(test)]
mod fuel_default_tests {
    use super::*;
    use fastnbt::nbt;
    use release_item_maps::{item_fuel, item_fuel_component, item_fuel_defaults};

    #[test]
    fn generated_fuel_defaults_preserve_ingredient_registration() -> Result<(), &'static str> {
        for (id, ticks) in [
            ("farmersdelight:canvas", 400),
            ("farmersdelight:straw", 100),
            ("farmersdelight:tree_bark", 200),
        ] {
            let carrier = "minecraft:iron_ingot";
            assert_eq!(item_fuel(id), Some(ticks));
            assert_eq!(
                item_fuel_component(id),
                Some(("minecraft:cooking_fuel", nbt!({"burn_time": ticks}))),
            );
            let bytes = item_fuel_defaults(id, carrier)
                .map_err(|_| "fuel encode")?
                .ok_or("fuel absent")?;
            let actual: Value = fastnbt::from_bytes(&bytes).map_err(|_| "fuel decode")?;
            assert_eq!(
                actual,
                nbt!({"id": carrier, "components": {
                    "minecraft:cooking_fuel": {"burn_time": ticks}
                }})
            );
        }
        assert_eq!(item_fuel_component("farmersdelight:rice_panicle"), None);
        assert!(
            item_fuel_defaults("farmersdelight:rice_panicle", "minecraft:iron_ingot")
                .map_err(|_| "ordinary encode")?
                .is_none()
        );
        Ok(())
    }
}
