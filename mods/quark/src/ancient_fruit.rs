use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    effects::{self, SOUND_PLAYERS},
    interaction::{self, InteractionExtension, ItemUse, ItemUseResult, ItemUseStagePhase},
    mobs::{self, MobsExtension},
    resources,
};

const CONFIG: &str = "ancient-wood.json";
const FRUIT: &str = "quark:ancient_fruit";
const TRIGGER: &str = "quark:ancient_fruit_overlevel";
const ADVANCEMENT: &str = "quark:advancement/content/ancient_apple_overlevel.json";
const LEVEL_100_POINTS: i32 = 30_970;
static XP: OnceLock<i32> = OnceLock::new();

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    if !crate::module_enabled(CONFIG) {
        return Ok(());
    }
    let settings = std::fs::read_to_string(moddedmc_api::data_dir().join(CONFIG))
        .ok()
        .and_then(|data| serde_json::from_str::<serde_json::Value>(&data).ok());
    let field = |name| settings.as_ref().and_then(|config| config.get(name));
    if field("ancientFruitGivesExp").and_then(serde_json::Value::as_bool) == Some(false) {
        return Ok(());
    }
    interaction::require()?.require_extension(InteractionExtension::ItemUseStages)?;
    interaction::require_player_experience()?;
    effects::require()?.require_player_sound()?;
    mobs::require()?.require_extension(MobsExtension::CriterionTriggers)?;
    let amount = field("ancientFruitExpValue")
        .and_then(serde_json::Value::as_i64)
        .and_then(|value| i32::try_from(value).ok())
        .unwrap_or(10)
        .max(1);
    let _ = XP.set(amount);
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let invalid = RegistrationError::InvalidDefinition;
    if XP.get().is_none() {
        return resources::require()
            .map_err(|_| invalid)?
            .disable_pack_resource(registry, ADVANCEMENT);
    }
    mobs::require()
        .map_err(|_| invalid)?
        .register_criterion_trigger(registry, TRIGGER)?;
    interaction::require()
        .map_err(|_| invalid)?
        .on_item_use_stages(registry, finish_fruit)
}

fn finish_fruit(context: &mut ItemUse<'_, ItemUseStagePhase>, _: u16) -> ItemUseResult {
    if context.phase != ItemUseStagePhase::Finish || context.item != FRUIT {
        return ItemUseResult::Pass;
    }
    let Some(entity) = context.player else {
        return ItemUseResult::Pass;
    };
    let Some(player) = entity.as_player() else {
        return ItemUseResult::Pass;
    };
    let Ok(experience) = interaction::require_player_experience() else {
        return ItemUseResult::Pass;
    };
    if experience
        .balance(&player)
        .is_some_and(|points| points >= LEVEL_100_POINTS)
        && let Ok(mobs) = mobs::require()
    {
        mobs.fire_criterion_trigger(entity, TRIGGER, "{}");
    }
    if let Some(&amount) = XP.get()
        && let Some(balance) = experience.balance(&player)
        && experience.compare(&player, balance, amount)
        && let (Ok(effects), Some(view)) = (effects::require(), entity.view())
    {
        effects.play_player_sound(
            entity,
            view.position,
            "minecraft:entity.experience_orb.pickup",
            SOUND_PLAYERS,
            1.0,
            1.0,
        );
    }
    ItemUseResult::Pass
}
