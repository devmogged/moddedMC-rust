//! Compare the effective registered stack components to the pinned Java FoodValues manifest.
use moddedmc_api::{Command, InterfaceUnavailable, Mod, RegistrationError, Registry, stacks};
use serde::{Deserialize, de::DeserializeOwned};

#[derive(Deserialize)]
struct Manifest {
    profiles: Vec<Profile>,
    vanilla_soup_overrides: Vec<Profile>,
}

#[derive(Deserialize)]
struct Profile {
    name: String,
    nutrition: Option<i32>,
    saturation: Option<f32>,
    saturation_modifier: Option<f32>,
    fast: Option<bool>,
    consume_seconds: Option<f32>,
    always_edible: Option<bool>,
    #[serde(default)]
    effects: Vec<SourceEffect>,
    item_id: Option<String>,
}

#[derive(Deserialize)]
struct SourceEffect {
    id: String,
    duration_ticks: i32,
    amplifier: i32,
    chance: f32,
    ambient: Option<bool>,
    show_particles: Option<bool>,
}

#[derive(Deserialize)]
struct Component<T> {
    value: T,
}

#[derive(Debug, Deserialize, PartialEq)]
struct Food {
    nutrition: i32,
    saturation: f32,
    can_always_eat: bool,
}

#[derive(Debug, Deserialize)]
struct Consumable {
    consume_seconds: f32,
    animation: String,
    sound: String,
    has_consume_particles: bool,
    on_consume_effects: Vec<ApplyEffects>,
}

#[derive(Debug, Deserialize)]
struct ApplyEffects {
    #[serde(rename = "type")]
    kind: String,
    probability: f32,
    effects: Vec<StatusEffect>,
}

#[derive(Debug, Deserialize, PartialEq)]
struct StatusEffect {
    id: String,
    duration: i32,
    amplifier: i32,
    ambient: bool,
    show_particles: bool,
    show_icon: bool,
}

#[derive(Debug, Deserialize)]
struct Remainder {
    id: String,
    count: Option<i32>,
}

struct Fixture;
impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        stacks::require()?.require_extension(stacks::StacksExtension::Component)
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        reg.add_command("fd_food_components", "Check released food defaults", 0)
    }

    fn command(&self, _tag: u64, _command: Command<'_>) -> i32 {
        match audit() {
            Ok(count) => {
                moddedmc_api::info(&format!("fd_food_components passed {count} items"));
                1
            }
            Err(error) => {
                moddedmc_api::error(&format!("fd_food_components failed: {error}"));
                0
            }
        }
    }
}

moddedmc_api::export_mod!(Fixture);

fn component<T: DeserializeOwned>(stack: &[u8], key: &str) -> Result<Option<T>, String> {
    stacks::require()
        .map_err(|_| "item stacks interface unavailable".to_owned())?
        .component(stack, key)
        .map(|bytes| {
            fastnbt::from_bytes::<Component<T>>(&bytes)
                .map(|component| component.value)
                .map_err(|error| format!("{key}: {error}"))
        })
        .transpose()
}

fn ids(profile: &str) -> Vec<String> {
    // ModItems.java binds these shared FoodValues profiles to several distinct registry entries.
    match profile {
        "PIE_SLICE" => [
            "apple_pie_slice",
            "sweet_berry_cheesecake_slice",
            "chocolate_pie_slice",
            "pumpkin_pie_slice",
        ]
        .map(|name| format!("farmersdelight:{name}"))
        .to_vec(),
        "COOKIES" => ["honey_cookie", "sweet_berry_cookie"]
            .map(|name| format!("farmersdelight:{name}"))
            .to_vec(),
        "POPSICLE" => vec!["farmersdelight:melon_popsicle".into()],
        "RABBIT_STEW_BUFF" => vec!["minecraft:rabbit_stew".into()],
        name => vec![format!("farmersdelight:{}", name.to_ascii_lowercase())],
    }
}

fn remainder(id: &str) -> (Option<&'static str>, u32) {
    // ModItems.java: bowlFoodItem stacks to 16; tomato sauce instead stacks to 64.
    let name = id.split_once(':').map_or(id, |(_, name)| name);
    match name {
        "apple_cider" | "glow_berry_custard" => (Some("minecraft:glass_bottle"), 16),
        "tomato_sauce" => (Some("minecraft:bowl"), 64),
        "fruit_salad"
        | "mixed_salad"
        | "nether_salad"
        | "cooked_rice"
        | "bone_broth"
        | "beef_stew"
        | "chicken_soup"
        | "vegetable_soup"
        | "fish_stew"
        | "fried_rice"
        | "pumpkin_soup"
        | "baked_cod_stew"
        | "noodle_soup"
        | "onion_soup"
        | "bacon_and_eggs"
        | "pasta_with_meatballs"
        | "pasta_with_mutton_chop"
        | "mushroom_rice"
        | "roasted_mutton_chops"
        | "vegetable_noodles"
        | "steak_and_potatoes"
        | "ratatouille"
        | "squid_ink_pasta"
        | "grilled_salmon"
        | "roast_chicken"
        | "stuffed_pumpkin"
        | "honey_glazed_ham"
        | "shepherds_pie"
        | "gleaming_salad"
        | "dog_food"
        | "beetroot_soup"
        | "mushroom_stew"
        | "rabbit_stew" => (Some("minecraft:bowl"), 16),
        _ => (None, 64),
    }
}

fn audit() -> Result<usize, String> {
    let source: Manifest = serde_json::from_str(include_str!(
        "../../../../mods/farmersdelight/food_values.json"
    ))
    .map_err(|error| error.to_string())?;
    let mut count = 0;
    let mut errors = Vec::new();
    for profile in &source.profiles {
        for id in ids(&profile.name) {
            count += 1;
            if let Err(error) = check(&id, profile) {
                errors.push(format!("{id}: {error}"));
            }
        }
    }
    for profile in &source.vanilla_soup_overrides {
        let id = profile
            .item_id
            .as_deref()
            .ok_or("missing vanilla soup ID")?;
        // Rabbit Stew uses RABBIT_STEW_BUFF under the released default config.
        if id != "minecraft:rabbit_stew" {
            count += 1;
            if let Err(error) = check(id, profile) {
                errors.push(format!("{id}: {error}"));
            }
        }
    }
    if errors.is_empty() {
        Ok(count)
    } else {
        Err(errors.join("; "))
    }
}

fn check(id: &str, profile: &Profile) -> Result<(), String> {
    let stack = fastnbt::to_bytes(&fastnbt::nbt!({"id": id, "count": 1i32}))
        .map_err(|error| error.to_string())?;
    let food: Option<Food> = component(&stack, "minecraft:food")?;
    let expected = profile
        .nutrition
        .map(|nutrition| Food {
            nutrition,
            saturation: profile.saturation.unwrap_or_else(|| {
                nutrition as f32 * profile.saturation_modifier.unwrap_or(0.) * 2.
            }),
            can_always_eat: profile.always_edible.unwrap_or(false),
        })
        .or(match id {
            // These release overrides add effects without replacing vanilla nutrition.
            "minecraft:mushroom_stew" | "minecraft:beetroot_soup" => Some(Food {
                nutrition: 6,
                saturation: 7.2,
                can_always_eat: false,
            }),
            _ => None,
        });
    if let Some(expected) = expected {
        if food.as_ref().is_none_or(|actual| {
            actual.nutrition != expected.nutrition
                || (actual.saturation - expected.saturation).abs() > 0.0001
                || actual.can_always_eat != expected.can_always_eat
        }) {
            return Err(format!("food {food:?}, expected {expected:?}"));
        }
    } else if id == "farmersdelight:apple_cider" {
        // A consumable without food is always usable in 26.3 and restores no hunger.
        if food.as_ref().is_some_and(|actual| {
            actual.nutrition != 0 || actual.saturation != 0.0 || !actual.can_always_eat
        }) {
            return Err(format!("effect-only drink has unexpected food {food:?}"));
        }
    } else {
        return Err("reference nutrition missing".into());
    }
    let consumable: Consumable =
        component(&stack, "minecraft:consumable")?.ok_or("missing consumable")?;
    let drink = matches!(profile.name.as_str(), "APPLE_CIDER" | "BONE_BROTH");
    let seconds = profile
        .consume_seconds
        .unwrap_or(if profile.fast == Some(true) { 0.8 } else { 1.6 });
    if (consumable.consume_seconds - seconds).abs() > 0.0001
        || consumable.animation != if drink { "drink" } else { "eat" }
        || consumable.sound
            != if drink {
                "minecraft:entity.generic.drink"
            } else {
                "minecraft:entity.generic.eat"
            }
        || consumable.has_consume_particles == drink
    {
        return Err(format!(
            "consumable timing/animation mismatch: {consumable:?}"
        ));
    }
    if consumable.on_consume_effects.len() != profile.effects.len() {
        return Err(format!(
            "effect count {}, expected {}",
            consumable.on_consume_effects.len(),
            profile.effects.len()
        ));
    }
    for (actual, source) in consumable.on_consume_effects.iter().zip(&profile.effects) {
        let id = match source.id.as_str() {
            "minecraft:confusion" => "minecraft:nausea",
            "minecraft:movement_speed" => "minecraft:speed",
            id => id,
        };
        let visible = source.show_particles.unwrap_or(true);
        let expected = StatusEffect {
            id: id.into(),
            duration: source.duration_ticks,
            amplifier: source.amplifier,
            ambient: source.ambient.unwrap_or(false),
            show_particles: visible,
            show_icon: visible,
        };
        if actual.kind != "apply_effects"
            || (actual.probability - source.chance).abs() > 0.0001
            || actual.effects.as_slice() != [expected]
        {
            return Err(format!("effect mismatch: {actual:?}"));
        }
    }
    let (expected_remainder, expected_limit) = remainder(id);
    let actual: Option<Remainder> = component(&stack, "minecraft:use_remainder")?;
    if actual.as_ref().map(|value| value.id.as_str()) != expected_remainder
        || actual
            .as_ref()
            .is_some_and(|value| value.count.unwrap_or(1) != 1)
    {
        return Err(format!(
            "remainder {actual:?}, expected {expected_remainder:?}"
        ));
    }
    let info = stacks::require()
        .map_err(|_| "missing stack interface")?
        .info(&stack)
        .ok_or("unreadable stack")?;
    if info.max_count != expected_limit {
        return Err(format!(
            "stack limit {}, expected {expected_limit}",
            info.max_count
        ));
    }
    Ok(())
}
