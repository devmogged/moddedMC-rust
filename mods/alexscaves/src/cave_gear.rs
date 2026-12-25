use crate::release_tool_properties as released;
use std::collections::HashMap;

use fastnbt::{Value, nbt};
use moddedmc_api::{
    RegistrationError, Registry,
    items::{self, Item},
};

#[derive(Clone, Copy)]
struct Gear {
    path: &'static str,
    name: &'static str,
    model: &'static str,
    stack: i32,
    durability: Option<i32>,
    rarity: &'static str,
    enchantment: Option<i32>,
    repair: Option<&'static str>,
    melee: Option<(f64, f64)>,
    attack_wear: Option<i32>,
}

impl Gear {
    const fn new(path: &'static str, name: &'static str, stack: i32) -> Self {
        Self {
            path,
            name,
            model: path,
            stack,
            durability: None,
            rarity: "common",
            enchantment: None,
            repair: None,
            melee: None,
            attack_wear: None,
        }
    }

    const fn durable(
        mut self,
        maximum: i32,
        enchantment: Option<i32>,
        repair: Option<&'static str>,
    ) -> Self {
        self.durability = Some(maximum);
        self.enchantment = enchantment;
        self.repair = repair;
        self
    }

    const fn model(mut self, model: &'static str) -> Self {
        self.model = model;
        self
    }

    const fn enchantable(mut self, value: i32) -> Self {
        self.enchantment = Some(value);
        self
    }

    const fn rarity(mut self, rarity: &'static str) -> Self {
        self.rarity = rarity;
        self
    }

    const fn melee(mut self, damage: f64, speed: f64) -> Self {
        self.melee = Some((damage, speed));
        self
    }

    const fn attack_wear(mut self, amount: i32) -> Self {
        self.attack_wear = Some(amount);
        self
    }
}

const GEAR: &[Gear] = &[
    Gear::new("holocoder", "Holocoder", 1),
    Gear::new("quarry_smasher", "Quarry Smasher", 1),
    Gear::new("seeking_arrow", "Seeking Arrow", 64),
    Gear::new("galena_gauntlet", "Galena Gauntlet", 1)
        .durable(
            400,
            Some(released::GALENA_GAUNTLET_ENCHANTABILITY),
            Some(crate::release_repair::GALENA_GAUNTLET),
        )
        .rarity("uncommon"),
    Gear::new("resistor_shield", "Resistor Shield", 1)
        .durable(
            1000,
            Some(released::RESISTOR_SHIELD_ENCHANTABILITY),
            Some("#alexscaves:repair_resistor_shield"),
        )
        .rarity("uncommon"),
    Gear::new("primitive_club", "Primitive Club", 1)
        .durable(
            released::PRIMITIVE_CLUB as i32,
            Some(released::PRIMITIVE_CLUB_ENCHANTABILITY),
            Some(crate::release_repair::PRIMITIVE_CLUB),
        )
        .melee(8.0, -3.75)
        .attack_wear(1)
        .model("primitive_club_inventory"),
    Gear::new("limestone_spear", "Limestone Spear", 16)
        .melee(3.0, -3.0)
        .model("limestone_spear_inventory"),
    Gear::new("extinction_spear", "Extinction Spear", 1)
        .durable(
            1300,
            Some(released::EXTINCTION_SPEAR_ENCHANTABILITY),
            Some("#alexscaves:repair_extinction_spear"),
        )
        .melee(8.0, -3.0)
        .attack_wear(1)
        .rarity("dark_red")
        .model("extinction_spear_inventory"),
    Gear::new("remote_detonator", "Remote Detonator", 1),
    Gear::new("raygun", "Raygun", 1).enchantable(released::RAYGUN_ENCHANTABILITY),
    Gear::new("depth_charge", "Depth Charge", 64),
    Gear::new("ink_bomb", "Ink Bomb", 64),
    Gear::new("glow_ink_bomb", "Glow Ink Bomb", 64),
    Gear::new("purple_soda_bottle_rocket", "Purple Soda Bottle Rocket", 64),
    Gear::new("floater", "Floater", 64),
    Gear::new("gazing_pearl", "Gazing Pearl", 1).rarity("uncommon"),
    Gear::new("magic_conch", "Magic Conch", 1)
        .durable(
            released::MAGIC_CONCH as i32,
            Some(released::MAGIC_CONCH_ENCHANTABILITY),
            None,
        )
        .rarity("uncommon"),
    Gear::new("sea_staff", "Sea Staff", 1)
        .durable(
            released::SEA_STAFF as i32,
            Some(released::SEA_STAFF_ENCHANTABILITY),
            None,
        )
        .rarity("uncommon")
        .model("sea_staff_inventory"),
    Gear::new("ortholance", "Ortholance", 1)
        .durable(released::ORTHOLANCE as i32, Some(1), None)
        .melee(5.0, -2.4)
        .rarity("uncommon")
        .model("ortholance_inventory"),
    Gear::new("totem_of_possession", "Totem of Possession", 1)
        .durable(
            1000,
            Some(released::TOTEM_OF_POSSESSION_ENCHANTABILITY),
            None,
        )
        .melee(2.0, -2.4)
        .rarity("uncommon"),
    Gear::new("desolate_dagger", "Desolate Dagger", 1)
        .durable(360, Some(10), Some(crate::release_repair::DESOLATE_DAGGER))
        .melee(3.0, -2.0)
        .attack_wear(1)
        .rarity("dark_red"),
    Gear::new("burrowing_arrow", "Burrowing Arrow", 64),
    Gear::new("dreadbow", "Dreadbow", 1)
        .durable(500, Some(released::DREADBOW_ENCHANTABILITY), None)
        .rarity("dark_red")
        .model("dreadbow_inventory"),
    Gear::new("shot_gum", "Shot Gum", 1),
    Gear::new("candy_cane_hook", "Candy Cane Hook", 1).durable(
        200,
        Some(released::CANDY_CANE_HOOK_ENCHANTABILITY),
        None,
    ),
    Gear::new("sack_of_sating", "Sack of Sating", 1).rarity("#ff8acd"),
    Gear::new("sugar_staff", "Sugar Staff", 1)
        .durable(
            released::SUGAR_STAFF as i32,
            Some(released::SUGAR_STAFF_ENCHANTABILITY),
            None,
        )
        .rarity("uncommon")
        .model("sugar_staff_inventory"),
    Gear::new("frostmint_spear", "Frostmint Spear", 16)
        .melee(5.0, -3.0)
        .model("frostmint_spear_inventory"),
];

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let defaults = items::require_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    let anvil = moddedmc_api::anvil::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for item in GEAR {
        let id = format!("alexscaves:{}", item.path);
        let mut components = HashMap::from([("minecraft:max_stack_size", Value::Int(item.stack))]);
        if let Some(maximum) = item.durability {
            components.insert("minecraft:max_damage", Value::Int(maximum));
            components.insert("minecraft:damage", Value::Int(0));
        }
        if let Some(enchantment) = item.enchantment {
            components.insert("minecraft:enchantable", nbt!({"value": enchantment}));
        }
        if let Some(repair) = item.repair
            && !anvil.defer_mod_material(registry, &id, repair)?
        {
            components.insert("minecraft:repairable", nbt!({"items": repair}));
        }
        if matches!(item.rarity, "dark_red" | "#ff8acd") {
            components.insert(
                "minecraft:custom_name",
                nbt!({"text": item.name, "color": item.rarity, "italic": 0i8}),
            );
        } else if item.rarity != "common" {
            components.insert("minecraft:rarity", Value::String(item.rarity.to_owned()));
        }
        if let Some((damage, speed)) = item.melee {
            components.insert(
                "minecraft:attribute_modifiers",
                Value::List(vec![
                    melee_modifier(&id, "attack_damage", damage),
                    melee_modifier(&id, "attack_speed", speed),
                ]),
            );
        }
        if let Some(wear) = item.attack_wear {
            // Vanilla successful-hit wear keeps Creative, Unbreaking and break handling.
            components.insert("minecraft:weapon", nbt!({"item_damage_per_attack": wear}));
        }
        if item.path == "primitive_club" {
            // PrimitiveClubItem.mineBlock wears the actual club twice on a
            // completed nonzero-hardness break, but has no mining bonuses
            // or special harvest tags. Keep native zero-hardness, Creative,
            // Unbreaking and break handling on the ordinary tool path.
            components.insert(
                "minecraft:tool",
                nbt!({"rules": [], "default_mining_speed": 1.0f32,
                    "damage_per_block": 2, "can_destroy_blocks_in_creative": 1i8}),
            );
        }
        if crate::spears::Kind::of(&id).is_some() {
            // The controller releases the throw; reaching the long held-use
            // deadline does not consume or launch anything.
            components.insert(
                "minecraft:consumable",
                nbt!({"animation": "spear", "consume_seconds": 3600.0f32, "has_consume_particles": 0i8}),
            );
        }
        components.extend(crate::static_materials::released_fire_component(&id));
        let carrier = "minecraft:paper";
        let stack =
            fastnbt::to_bytes(&nbt!({"id": carrier, "count": 1i32, "components": components}))
                .map_err(|_| RegistrationError::InvalidDefinition)?;
        defaults.add_item(
            registry,
            &Item {
                id: &id,
                display_name: item.name,
                carrier,
                model: &format!("alexscaves:item/{}", item.model),
            },
            &stack,
        )?;
    }
    Ok(())
}

pub(crate) fn melee_modifier(id: &str, name: &str, amount: f64) -> Value {
    nbt!({
        "id": format!("{id}/{name}"),
        "type": format!("minecraft:{name}"),
        "amount": amount,
        "operation": "add_value",
        "slot": "mainhand",
    })
}
