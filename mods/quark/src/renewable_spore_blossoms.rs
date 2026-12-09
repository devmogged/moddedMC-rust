//! RenewableSporeBlossomsModule, released default probability 0.2.
use std::{fs, io::ErrorKind, sync::OnceLock};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::World,
    effects::{self, Effects},
    entities::Entity,
    interaction::{self, InteractionExtension},
    stacks::{self, ItemStacks},
};
use rand::Rng;

use crate::CONTENT;

const DEFAULT_CHANCE: f64 = 0.2;
static CHANCE: OnceLock<f64> = OnceLock::new();
static STACKS: OnceLock<ItemStacks> = OnceLock::new();
static EFFECTS: OnceLock<Effects> = OnceLock::new();
static BLOSSOM_STATE: OnceLock<u32> = OnceLock::new();
static BLOSSOM_STACK: OnceLock<Vec<u8>> = OnceLock::new();

fn parse_chance(text: &str) -> Option<f64> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    let object = value.as_object()?;
    let mut enabled = true;
    let mut chance = DEFAULT_CHANCE;
    for (key, value) in object {
        match key.as_str() {
            "enabled" => enabled = value.as_bool()?,
            "boneMealChance" => chance = value.as_f64().filter(|n| n.is_finite())?,
            _ => return None,
        }
    }
    Some(if enabled { chance } else { 0.0 })
}

fn load_chance() -> f64 {
    let path = moddedmc_api::data_dir().join("renewable-spore-blossoms.json");
    match fs::read_to_string(path) {
        Ok(text) => parse_chance(&text).unwrap_or_else(|| {
            moddedmc_api::error(
                "quark: invalid renewable-spore-blossoms.json; disabling this module",
            );
            0.0
        }),
        Err(err) if err.kind() == ErrorKind::NotFound => DEFAULT_CHANCE,
        Err(err) => {
            moddedmc_api::error(&format!(
                "quark: cannot read renewable-spore-blossoms.json: {err}; disabling this module"
            ));
            0.0
        }
    }
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    let interaction = interaction::require()?;
    interaction.require_extension(InteractionExtension::Bonemeal)?;
    let _ = STACKS.set(stacks::require()?);
    let _ = EFFECTS.set(effects::require()?);
    let _ = CHANCE.set(load_chance());
    Ok(())
}

fn succeeds(chance: f64, roll: f64) -> bool {
    chance > 0.0 && roll < chance
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    interaction::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_bonemeal(reg, |world, actor, pos, state| {
            crate::chorus_behavior::bonemeal(world, pos, state)
                || bonemeal(world, actor, pos, state)
        })
}

fn bonemeal(world: World<'_>, _actor: Option<Entity<'_>>, pos: Pos, observed: u32) -> bool {
    let chance = CHANCE.get().copied().unwrap_or_default();
    if chance <= 0.0 {
        return false;
    }
    let Some(content) = CONTENT.get() else {
        return false;
    };
    let state = if let Some(state) = BLOSSOM_STATE.get() {
        *state
    } else if let Some(state) = content.state("minecraft:spore_blossom") {
        *BLOSSOM_STATE.get_or_init(|| state)
    } else {
        return false;
    };
    if observed != state {
        return false;
    }
    let center = [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 0.5,
        f64::from(pos.z) + 0.5,
    ];
    let mut rng = rand::rng();
    if succeeds(chance, rng.random::<f64>()) {
        let data = BLOSSOM_STACK.get_or_init(|| {
            fastnbt::to_bytes(&fastnbt::nbt!({"id":"minecraft:spore_blossom","count":1i32}))
                .expect("static vanilla item stack")
        });
        let mut position = center.map(|p| p + rng.random_range(-0.25..0.25));
        // Vanilla Block.popResource centers the 0.25-high item entity.
        position[1] -= 0.125;
        let motion = [
            rng.random_range(-0.1..0.1),
            0.2,
            rng.random_range(-0.1..0.1),
        ];
        if let Some(stacks) = STACKS.get() {
            stacks.spawn(world, position, motion, data);
        }
    }
    // The release marks every eligible use successful, including failed rolls.
    // 26.3's level event 1505 still plays the native sound, but its particle
    // handler now skips blocks that don't implement BonemealableBlock (or
    // water). Supply the missing growth particles for this vanilla blossom.
    if let Some(effects) = EFFECTS.get() {
        effects.particles(
            world,
            "minecraft:happy_villager",
            [center[0], f64::from(pos.y) + 0.85, center[2]],
            [0.25, 0.12, 0.25],
            0.02,
            15,
        );
    }
    // Host owns the single debit and native sound.
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn source_probability_and_disabled_threshold() {
        assert!(!succeeds(0.0, 0.0));
        assert!(!succeeds(-0.1, 0.0));
        assert!(succeeds(DEFAULT_CHANCE, 0.199999));
        assert!(!succeeds(DEFAULT_CHANCE, 0.2));
        assert!(succeeds(1.0, 0.999999));
        assert!(succeeds(1.1, 0.999999));
        let hits = (0..1000)
            .filter(|i| succeeds(DEFAULT_CHANCE, f64::from(*i) / 1000.0))
            .count();
        assert_eq!(hits, 200);
    }

    #[test]
    fn source_config_default_and_explicit_values() {
        assert_eq!(parse_chance("{}"), Some(0.2));
        assert_eq!(parse_chance(r#"{"boneMealChance":0.0}"#), Some(0.0));
        assert_eq!(parse_chance(r#"{"boneMealChance":1.0}"#), Some(1.0));
        assert_eq!(parse_chance(r#"{"boneMealChance":-1.0}"#), Some(-1.0));
        assert_eq!(
            parse_chance(r#"{"enabled":false,"boneMealChance":1.0}"#),
            Some(0.0)
        );
        assert_eq!(parse_chance(r#"{"enabled":true}"#), Some(0.2));
        assert_eq!(parse_chance(r#"{"enabled":"false"}"#), None);
        assert_eq!(parse_chance(r#"{"boneMealChance":"1"}"#), None);
        assert_eq!(parse_chance(r#"{"typo":1}"#), None);
    }
}
