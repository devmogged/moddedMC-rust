//! RenewableSporeBlossomsModule, released default probability 0.2.
use std::{fs, io::ErrorKind, sync::OnceLock};

use moddedmc_api::{
    InterfaceUnavailable,
    abi::UNLOADED_STATE,
    effects::{self, Effects, SOUND_BLOCKS},
    interaction::{self, InteractionExtension, UseOnBlock, UseResult},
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
    if object.is_empty() {
        return Some(DEFAULT_CHANCE);
    }
    if object.len() != 1 {
        return None;
    }
    object
        .get("boneMealChance")?
        .as_f64()
        .filter(|n| n.is_finite())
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
    interaction.require_extension(InteractionExtension::VanillaItemUse)?;
    let _ = STACKS.set(stacks::require()?);
    let _ = EFFECTS.set(effects::require()?);
    let _ = CHANCE.set(load_chance());
    Ok(())
}

fn succeeds(chance: f64, roll: f64) -> bool {
    chance > 0.0 && roll < chance
}

pub(crate) fn bonemeal(args: &mut UseOnBlock<'_>) -> UseResult {
    let chance = CHANCE.get().copied().unwrap_or_default();
    if chance <= 0.0
        || args.stack.count() == 0
        || !matches!(args.item, "bone_meal" | "minecraft:bone_meal")
    {
        return UseResult::Pass;
    }
    let Some(content) = CONTENT.get() else {
        return UseResult::Pass;
    };
    let state = if let Some(state) = BLOSSOM_STATE.get() {
        *state
    } else if let Some(state) = content.state("minecraft:spore_blossom") {
        *BLOSSOM_STATE.get_or_init(|| state)
    } else {
        return UseResult::Pass;
    };
    let mut observed = [UNLOADED_STATE];
    if !args.world.read(&[args.position], &mut observed) || observed[0] != state {
        return UseResult::Pass;
    }
    let center = [
        f64::from(args.position.x) + 0.5,
        f64::from(args.position.y) + 0.5,
        f64::from(args.position.z) + 0.5,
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
            stacks.spawn(args.world, position, motion, data);
        }
    }
    // The event consumes even unsuccessful rolls. Vanilla's outer creative use
    // preserves the original count, as does Pumpkin's vanilla bone meal path.
    if !args.creative {
        args.stack.shrink(1);
    }
    // Generic visual/audio feedback; exact vanilla growth world-event and the
    // dispenser path need the native bonemeal event hook.
    if let Some(effects) = EFFECTS.get() {
        effects.particles(
            args.world,
            "minecraft:happy_villager",
            center,
            [0.25; 3],
            0.0,
            15,
        );
        effects.play_sound(
            args.world,
            center,
            "minecraft:item.bone_meal.use",
            SOUND_BLOCKS,
            1.0,
            1.0,
        );
    }
    UseResult::Success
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
        assert_eq!(parse_chance(r#"{"boneMealChance":"1"}"#), None);
        assert_eq!(parse_chance(r#"{"typo":1}"#), None);
    }
}
