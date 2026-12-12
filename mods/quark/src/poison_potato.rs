//! Quark 4.1-490 PoisonPotatoUsageModule.
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, abi,
    content::{Content, WorldExtension},
    effects::{self, Effects, ParticleOption},
    interaction::{self, Interaction, InteractionExtension, UseMob, UseResult},
    mobs::{self, JuvenileRetention, Mobs, MobsExtension},
    resources,
};

struct Host {
    retention: JuvenileRetention,
    mobs: Mobs,
    interaction: Interaction,
    effects: Effects,
    chance: f64,
    poison: bool,
}

static HOST: OnceLock<Host> = OnceLock::new();

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    let config = std::fs::read_to_string(moddedmc_api::data_dir().join("poison-potato-usage.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .unwrap_or_default();
    if config["enabled"] == false {
        resources::require()?;
        return Ok(());
    }
    let interaction = interaction::require()?;
    interaction.require_extension(InteractionExtension::PreLivingUse)?;
    content.require_extension(WorldExtension::Random)?;
    content.require_extension(WorldExtension::RandomDistributions)?;
    let mobs = mobs::require()?;
    mobs.require_extension(MobsExtension::Advancements)?;
    let effects = effects::require()?;
    effects.require_effect_flags()?;
    effects.require_particle_options()?;
    let _ = HOST.set(Host {
        retention: mobs::require_juvenile_retention()?,
        interaction,
        mobs,
        effects,
        chance: config["chance"].as_f64().unwrap_or(0.1),
        poison: config["poisonEffect"].as_bool().unwrap_or(true),
    });
    Ok(())
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let Some(host) = HOST.get() else {
        return resources::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .disable_pack_resource(reg, "quark:advancement/content/poison_baby.json");
    };
    host.retention.enable(reg);
    host.interaction.on_pre_use_living(reg, feed)
}

fn feed(args: &mut UseMob<'_>) -> UseResult {
    let (Some(host), Some(mob), Some(player)) = (HOST.get(), args.mob, args.player) else {
        return UseResult::Pass;
    };
    if !host.retention.eligible(mob)
        || args
            .stack
            .read()
            .as_deref()
            .and_then(crate::item_id)
            .as_deref()
            != Some("minecraft:poisonous_potato")
    {
        return UseResult::Pass;
    }
    let Some(view) = mob.view() else {
        return UseResult::Pass;
    };
    let success = args.creative || args.world.random_double().is_some_and(|n| n < host.chance);
    if success && !host.retention.retain(mob) {
        return UseResult::Pass;
    }
    let pitch = if success {
        0.25
    } else {
        0.5 + args.world.random_float().unwrap_or_default() / 2.0
    };
    host.effects.play_sound(
        args.world,
        view.position,
        "minecraft:entity.generic.eat",
        abi::SOUND_NEUTRAL,
        0.5,
        pitch,
    );
    if success {
        host.effects.particles_with_options(
            args.world,
            "minecraft:entity_effect",
            view.position,
            [0.2, 0.8, 0.0],
            1.0,
            0,
            ParticleOption::EntityEffect {
                argb: [0, 255, 255, 255],
            },
            None,
        );
        host.mobs
            .award_advancement(player, "quark:content/poison_baby", "poison_baby");
        if host.poison {
            host.effects
                .add_effect_with_flags(mob, "minecraft:poison", 80, 0, false, true, true);
        }
    } else {
        host.effects.particles(
            args.world,
            "minecraft:smoke",
            view.position,
            [0.0, 0.1, 0.0],
            1.0,
            0,
        );
    }
    if !args.creative {
        args.stack.shrink(1);
    }
    UseResult::Success
}
