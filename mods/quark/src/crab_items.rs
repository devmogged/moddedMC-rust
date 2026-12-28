//! CrabsModule's raw and cooked legs, shell and fisherman offer.

use std::{fs, io::ErrorKind};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, brewing,
    content::World,
    effects::{self, EffectCategory, EffectInstance, EffectModifier, EffectModifierOperation},
    entities::Entity,
    items::{self, Item},
    villager_trades,
};

struct Config {
    enabled: bool,
    enable_brewing: bool,
    add_fisherman_trade: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            enable_brewing: true,
            add_fisherman_trade: true,
        }
    }
}

impl Config {
    // None disables this module. Some(false) still enables its resilience effect.
    fn enabled_brewing(&self) -> Option<bool> {
        self.enabled.then_some(self.enable_brewing)
    }

    fn load() -> Self {
        let file = moddedmc_api::data_dir().join("crabs.json");
        match fs::read_to_string(file) {
            Ok(text) => Self::parse(&text).unwrap_or_else(|| {
                moddedmc_api::error("quark: invalid crabs.json; using release defaults");
                Self::default()
            }),
            Err(error) if error.kind() == ErrorKind::NotFound => Self::default(),
            Err(error) => {
                moddedmc_api::error(&format!("quark: cannot read crabs.json: {error}"));
                Self::default()
            }
        }
    }

    fn parse(text: &str) -> Option<Self> {
        let value: serde_json::Value = serde_json::from_str(text).ok()?;
        let fields = value.as_object()?;
        let flag = |key| {
            fields
                .get(key)
                .map_or(Some(true), serde_json::Value::as_bool)
        };
        Some(Self {
            enabled: flag("enabled")?,
            enable_brewing: flag("enableBrewing")?,
            add_fisherman_trade: flag("addCrabLegToFishermanTrades")?,
        })
    }
}

const RAW: Item<'static> = Item {
    id: crate::release_trades::CRAB_LEG.cost,
    display_name: "Raw Crab Leg",
    carrier: "minecraft:cod",
    model: "quark:item/crab_leg",
};
const COOKED: Item<'static> = Item {
    id: "quark:cooked_crab_leg",
    display_name: "Cooked Crab Leg",
    carrier: "minecraft:cooked_cod",
    model: "quark:item/cooked_crab_leg",
};

const RESILIENCE: &str = "quark:resilience";
const COLOR: i32 = 0x5b1a04;
const FORMS: [&str; 3] = [
    "minecraft:potion",
    "minecraft:splash_potion",
    "minecraft:lingering_potion",
];
const POTIONS: [(&str, i32, u8); 3] = [
    ("quark.resilience", 3600, 0),
    ("quark.long_resilience", 9600, 0),
    ("quark.strong_resilience", 1800, 1),
];

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    brewing::require()?;
    effects::require()?.require_custom_effects()
}

fn potion(form: &str, name: &str) -> Result<Vec<u8>, RegistrationError> {
    let contents = if name.starts_with("minecraft:") {
        fastnbt::nbt!({ "potion": name })
    } else {
        fastnbt::nbt!({ "custom_name": name, "custom_color": COLOR })
    };
    fastnbt::to_bytes(&fastnbt::nbt!({
        "id": form,
        "count": 1i32,
        "components": { "minecraft:potion_contents": contents }
    }))
    .map_err(|_| RegistrationError::InvalidDefinition)
}

fn register_resilience(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    effects::require()
        .map_err(missing)?
        .register_custom_effect(
            reg,
            RESILIENCE,
            EffectCategory::Beneficial,
            COLOR as u32,
            &[EffectModifier {
                attribute: "minecraft:knockback_resistance",
                id: "quark:resilience_knockback_resistance",
                amount: 0.5,
                operation: EffectModifierOperation::AddValue,
            }],
            |_: World<'_>, _: Entity<'_>, _: EffectInstance| true,
        )
}

fn register_brewing(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let brewing = brewing::require().map_err(missing)?;
    for (name, duration, amplifier) in POTIONS {
        brewing.add_named_effect(reg, name, RESILIENCE, duration, amplifier)?;
        for (form, ingredient, output) in [
            (FORMS[0], "minecraft:gunpowder", FORMS[1]),
            (FORMS[1], "minecraft:dragon_breath", FORMS[2]),
        ] {
            brewing.add_recipe(
                reg,
                &potion(form, name)?,
                ingredient,
                &potion(output, name)?,
            )?;
        }
    }
    // PotionBrewing's mixes retain the container type (including splash and lingering).
    for form in FORMS {
        for (input, ingredient, output) in [
            ("minecraft:water", "quark:crab_shell", "minecraft:mundane"),
            ("minecraft:awkward", "quark:crab_shell", POTIONS[0].0),
            (POTIONS[0].0, "minecraft:redstone", POTIONS[1].0),
            (POTIONS[0].0, "minecraft:glowstone_dust", POTIONS[2].0),
        ] {
            brewing.add_recipe(
                reg,
                &potion(form, input)?,
                ingredient,
                &potion(form, output)?,
            )?;
        }
    }
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let config = Config::load();
    let Some(enable_brewing) = config.enabled_brewing() else {
        return Ok(());
    };
    let unavailable = |_| RegistrationError::InvalidDefinition;
    let defaults = items::require_defaults().map_err(unavailable)?;
    for (item, nutrition, modifier) in [(RAW, 1i32, 0.3f32), (COOKED, 8, 0.8)] {
        let stack = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": item.carrier,
            "components": {
                "minecraft:food": {
                    "nutrition": nutrition,
                    "saturation": nutrition as f32 * modifier * 2.0,
                    "can_always_eat": false
                }
            }
        }))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        defaults.add_item(registry, &item, &stack)?;
    }
    if enable_brewing {
        items::require().map_err(unavailable)?.add_item(
            registry,
            &Item {
                id: "quark:crab_shell",
                display_name: "Crab Shell",
                carrier: "minecraft:paper",
                model: "quark:item/crab_shell",
            },
        )?;
    }
    // The released effect remains available to other sources even without brewing.
    register_resilience(registry)?;
    if enable_brewing {
        register_brewing(registry)?;
    }
    if config.add_fisherman_trade {
        villager_trades::require()
            .map_err(unavailable)?
            .register(registry, &crate::release_trades::CRAB_LEG)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::Config;

    #[test]
    fn resilience_registration_follows_module_not_brewing_flag() {
        for (enabled, brewing, expected) in [
            (false, false, None),
            (false, true, None),
            (true, false, Some(false)),
            (true, true, Some(true)),
        ] {
            let config = Config::parse(&format!(
                "{{\"enabled\":{enabled},\"enableBrewing\":{brewing},\"addCrabLegToFishermanTrades\":false}}"
            ))
            .unwrap();
            assert_eq!(config.enabled_brewing(), expected);
            assert!(!config.add_fisherman_trade);
        }
    }

    #[test]
    fn default_brewing_and_independent_released_settings_stay_unchanged() {
        let defaults = Config::parse("{}").unwrap();
        assert_eq!(defaults.enabled_brewing(), Some(true));
        assert!(defaults.add_fisherman_trade);

        let config = Config::parse(
            r#"{"enableBrewing":false,"resilienceRequiredForAllEffects":true}"#,
        )
        .unwrap();
        assert_eq!(config.enabled_brewing(), Some(false));
        assert!(config.add_fisherman_trade);
        assert!(Config::parse(r#"{"enableBrewing":"false"}"#).is_none());
    }
}
