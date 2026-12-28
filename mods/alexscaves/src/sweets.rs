use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::{self, World, WorldExtension},
    effects::{self, EffectCategory, EffectInstance, EffectModifier, EffectModifierOperation},
    entities::Entity,
    interaction::{
        self, InteractionExtension, ItemUse, ItemUseControl, ItemUseResult, ItemUseStagePhase,
    },
    items,
};

use crate::static_materials::register_item;

const SUGAR_RUSH: &str = "alexscaves:sugar_rush";
const SUGAR_RUSH_TICKS: i32 = 200;
const FLOAT_RANDOM_RANGE: i32 = 1 << 24;
const COLORS: [(&str, &str); 5] = [
    ("red", "Red"),
    ("green", "Green"),
    ("yellow", "Yellow"),
    ("blue", "Blue"),
    ("pink", "Pink"),
];

struct Food {
    path: &'static str,
    name: &'static str,
    nutrition: i32,
    saturation: f32,
    seconds: f32,
    sugar_rush: f32,
}

const SWEETS: [Food; 4] = [
    Food {
        path: "peppermint_powder",
        name: "Peppermint Powder",
        nutrition: 1,
        saturation: 0.1,
        seconds: 0.8,
        sugar_rush: 0.01,
    },
    Food {
        path: "gumball_pile",
        name: "Gumball Pile",
        nutrition: 3,
        saturation: 0.2,
        seconds: 1.6,
        sugar_rush: 0.01,
    },
    Food {
        path: "caramel",
        name: "Caramel",
        nutrition: 2,
        saturation: 0.3,
        seconds: 1.6,
        sugar_rush: 0.04,
    },
    Food {
        path: "caramel_apple",
        name: "Caramel Apple",
        nutrition: 6,
        saturation: 0.2,
        seconds: 1.6,
        sugar_rush: 0.02,
    },
];

const COLORED_FOODS: [Food; 2] = [
    Food {
        path: "sweetish_fish",
        name: "Sweetish Fish",
        nutrition: 2,
        saturation: 0.2,
        seconds: 1.6,
        sugar_rush: 0.01,
    },
    Food {
        path: "gelatin",
        name: "Gelatin",
        nutrition: 3,
        saturation: 0.25,
        seconds: 1.6,
        sugar_rush: 0.01,
    },
];

impl Food {
    fn components(&self) -> fastnbt::Value {
        fastnbt::nbt!({
            "minecraft:food": {
                "nutrition": self.nutrition,
                "saturation": self.nutrition as f32 * self.saturation * 2.0,
            },
            "minecraft:consumable": {
                "animation": "eat",
                "consume_seconds": self.seconds,
                "has_consume_particles": 1i8,
            },
        })
    }
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    content::require()?.require_extension(WorldExtension::Random)?;
    interaction::require()?.require_extension(InteractionExtension::ItemUseControl)?;
    effects::require()?.require_custom_effects()
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let defaults = items::require_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    for food in &SWEETS {
        register_item(defaults, registry, food.path, food.name, food.components())?;
    }
    for food in &COLORED_FOODS {
        for (color, label) in COLORS {
            register_item(
                defaults,
                registry,
                &format!("{}_{color}", food.path),
                &format!("{label} {}", food.name),
                food.components(),
            )?;
        }
    }
    effects::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register_custom_effect(
            registry,
            SUGAR_RUSH,
            EffectCategory::Beneficial,
            0xffa4eb,
            &[EffectModifier {
                attribute: "minecraft:movement_speed",
                id: SUGAR_RUSH,
                amount: f64::from(0.7f32),
                operation: EffectModifierOperation::AddMultipliedTotal,
            }],
            sugar_rush_tick,
        )?;
    interaction::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_item_use_control(registry, use_control)
}

fn use_control(context: &mut ItemUse<'_, ItemUseStagePhase>, elapsed: u32) -> ItemUseControl {
    if context.item == crate::candy_cane_hook::ID {
        return crate::candy_cane_hook::use_item(context);
    }
    if context.item == crate::totem_of_possession::ID {
        return crate::totem_of_possession::use_item(context, elapsed);
    }
    if context.item == crate::licowitch::crucible::TREAT {
        return crate::licowitch::crucible::use_treat(context);
    }
    if context.item == crate::galena_gauntlet::ID {
        return crate::galena_gauntlet::use_item(context);
    }
    if context.item == crate::abyssal_waves::ORTHOLANCE {
        return crate::abyssal_waves::use_charge(context, elapsed);
    }
    if context.item == crate::dreadbow::ID {
        return crate::dreadbow::use_item(context, elapsed);
    }
    if context.item == crate::raygun::ID {
        return crate::raygun::use_item(context, elapsed);
    }
    if context.item == crate::extinction_spear::ITEM {
        return crate::extinction_spear::use_item(context, elapsed);
    }
    if crate::spears::Kind::of(context.item).is_some() {
        return crate::spears::use_spear(context, elapsed);
    }
    use_stage(context, elapsed.min(u32::from(u16::MAX)) as u16).into()
}

fn sugar_rush_tick(_: World<'_>, _: Entity<'_>, _: EffectInstance) -> bool {
    // shortcut: local time scaling and client feedback land with the Candy Cavity mechanics.
    true
}

fn sugar_rush_chance(path: &str) -> Option<f32> {
    if let Some(food) = SWEETS.iter().find(|food| path == food.path) {
        return Some(food.sugar_rush);
    }
    if let Some((family, color)) = path.rsplit_once('_')
        && COLORS.iter().any(|&(id, _)| id == color)
        && let Some(food) = COLORED_FOODS.iter().find(|food| food.path == family)
    {
        return Some(food.sugar_rush);
    }
    let pastry = path.strip_prefix("frosted_").unwrap_or(path);
    if matches!(
        pastry,
        "gingerbread_block"
            | "gingerbread_stairs"
            | "gingerbread_slab"
            | "gingerbread_wall"
            | "gingerbread_bricks"
            | "gingerbread_brick_stairs"
            | "gingerbread_brick_slab"
            | "gingerbread_brick_wall"
            | "gingerbread_crumbs"
    ) || path.starts_with("rock_candy_")
    {
        return Some(0.01);
    }
    match path {
        "vanilla_ice_cream" | "chocolate_ice_cream" | "sweetberry_ice_cream" => Some(0.03),
        "sundae" => Some(0.2),
        "hot_chocolate_bottle" | "cake_layer" => Some(0.02),
        "sundrop" => Some(0.05),
        "block_of_frosting"
        | "block_of_vanilla_frosting"
        | "block_of_chocolate_frosting"
        | "sweet_puff" => Some(0.02),
        "block_of_chocolate"
        | "block_of_frosted_chocolate"
        | "block_of_polished_chocolate"
        | "block_of_chiseled_chocolate"
        | "candy_cane_block"
        | "chiseled_candy_cane_block"
        | "stripped_candy_cane_block"
        | "frostmint"
        | "sugar_glass"
        | "small_peppermint"
        | "large_peppermint"
        | "cookie_block"
        | "wafer_cookie_block"
        | "wafer_cookie_stairs"
        | "wafer_cookie_slab"
        | "wafer_cookie_wall"
        | "dough_block"
        | "lollipop_bunch"
        | "purple_soda_bottle"
        | "sprinkles"
        | "candy_cane"
        | "sharpened_candy_cane"
        | "candy_cane_pole"
        | "stripped_candy_cane_pole"
        | "gummy_ring_red"
        | "gummy_ring_green"
        | "gummy_ring_yellow"
        | "gummy_ring_blue"
        | "gummy_ring_pink" => Some(0.01),
        _ => None,
    }
}

fn use_stage(context: &mut ItemUse<'_, ItemUseStagePhase>, elapsed: u16) -> ItemUseResult {
    if context.item == crate::magic_conch::ID {
        return crate::magic_conch::use_conch(context, elapsed);
    }
    if context.phase == ItemUseStagePhase::Start {
        if context.item == crate::sea_staff::ID {
            return crate::sea_staff::use_staff(context);
        }
        if context.item == crate::sugar_staff::ID {
            return crate::sugar_staff::use_staff(context);
        }
        return crate::discovery::use_research_item(context);
    }
    if context.phase == ItemUseStagePhase::Finish
        && let Some(player) = context.player
    {
        crate::radiation::finish_food(player, context.item);
    }
    if context.phase == ItemUseStagePhase::Finish
        && let Some(player) = context.player
        && let Some(chance) = context
            .item
            .strip_prefix("alexscaves:")
            .and_then(sugar_rush_chance)
        && let Some(roll) = context.world.random_int(FLOAT_RANDOM_RANGE)
        && roll as f32 / (FLOAT_RANDOM_RANGE as f32) < chance
    {
        let ticks = if context.item == "alexscaves:sundae" {
            2 * SUGAR_RUSH_TICKS
        } else {
            SUGAR_RUSH_TICKS
        };
        player.add_effect(SUGAR_RUSH, ticks, 0, false, true);
    }
    ItemUseResult::Pass
}
