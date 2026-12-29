//! Quark 4.1-490 tame parrot feeding and its loaded-tick egg clock.

use moddedmc_api::{
    InterfaceUnavailable,
    content::World,
    effects::SOUND_NEUTRAL,
    entities::Entity,
    interaction::{UseMob, UseResult},
    mobs::TameFamily,
    stacks::{self, ItemStacks},
    tags::{self, Tags},
};

use super::{COLORS, HOST, PARROT, VARIANT, egg_stack};

const TIMER: &str = "quark:parrot_egg_timer";
const FOOD: &str = "quark:parrot_feed";

#[derive(serde::Deserialize)]
#[serde(default)]
struct Settings {
    chance: f64,
    egg_time: i32,
    #[serde(rename = "eggTime", deserialize_with = "released_egg_time")]
    released_egg_time: Option<i32>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            chance: 0.05,
            egg_time: 12_000,
            released_egg_time: None,
        }
    }
}

fn released_egg_time<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<i32>, D::Error> {
    <i32 as serde::Deserialize>::deserialize(deserializer).map(Some)
}

impl Settings {
    fn egg_time(&self) -> i32 {
        // The release uses eggTime; retain the existing native egg_time spelling.
        self.released_egg_time.unwrap_or(self.egg_time)
    }
}

pub(super) struct Laying {
    tags: Tags,
    drops: ItemStacks,
    settings: Settings,
}

impl Laying {
    pub(super) fn require() -> Result<Self, InterfaceUnavailable> {
        let settings = std::fs::read(moddedmc_api::data_dir().join("parrot-eggs.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Ok(Self {
            tags: tags::require()?,
            drops: stacks::require()?,
            settings,
        })
    }

    fn tagged(&self, stack: &[u8]) -> bool {
        crate::item_id(stack).is_some_and(|id| self.tags.contains("item", FOOD, &id))
    }

    fn payer(
        &self,
        ctx: &mut UseMob<'_>,
        native: moddedmc_api::native_mobs::NativeMobs,
    ) -> Option<Payer> {
        let clicked = ctx.stack.read().is_some_and(|stack| self.tagged(&stack));
        if ctx.main_hand && clicked {
            return Some(Payer::Main);
        }
        let other = native.opposite_hand(ctx)?;
        if !ctx.main_hand && self.tagged(&other) {
            return Some(Payer::Main);
        }
        if ctx.main_hand {
            self.tagged(&other).then_some(Payer::Offhand(other))
        } else {
            clicked.then_some(Payer::ObserveOnly)
        }
    }

    fn pay(
        &self,
        ctx: &mut UseMob<'_>,
        native: moddedmc_api::native_mobs::NativeMobs,
        payer: Payer,
    ) -> bool {
        match payer {
            Payer::Main => {
                if !ctx.creative {
                    ctx.stack.shrink(1);
                }
                true
            }
            Payer::Offhand(before) => native.consume_opposite_hand(ctx, &before),
            Payer::ObserveOnly => false,
        }
    }
}

enum Payer {
    Main,
    Offhand(Vec<u8>),
    ObserveOnly,
}

#[derive(serde::Deserialize, serde::Serialize)]
struct Clock {
    remaining: i32,
}

fn remaining(parrot: Entity<'_>) -> i32 {
    parrot
        .data(TIMER)
        .and_then(|bytes| fastnbt::from_bytes::<Clock>(&bytes).ok())
        .map_or(0, |clock| clock.remaining)
}

fn set_remaining(parrot: Entity<'_>, remaining: i32) -> bool {
    if remaining <= 0 {
        return parrot.set_data(TIMER, &[]);
    }
    fastnbt::to_bytes(&Clock { remaining }).is_ok_and(|bytes| parrot.set_data(TIMER, &bytes))
}

pub(super) fn feed(ctx: &mut UseMob<'_>) -> UseResult {
    let (Some(host), Some(parrot), Some(_)) = (HOST.get(), ctx.mob, ctx.player) else {
        return UseResult::Pass;
    };
    if parrot.registry_id() != PARROT {
        return UseResult::Pass;
    }
    let Some(payer) = host.laying.payer(ctx, host.hatch) else {
        return UseResult::Pass;
    };
    let Some(view) = parrot.view() else {
        return UseResult::Pass;
    };
    let body = parrot.body();
    let spread = body.map_or([0.5, 0.9, 0.5], |body| {
        std::array::from_fn(|axis| body.max[axis] - body.min[axis])
    });
    if remaining(parrot) > 0 {
        host.effects
            .particles(ctx.world, "minecraft:heart", view.position, spread, 0., 1);
        return UseResult::Pass;
    }
    if host.mobs.tame_status(parrot, TameFamily::TamableAnimal) != Some(true) {
        return UseResult::Pass;
    }
    if !ctx.main_hand || !host.laying.pay(ctx, host.hatch, payer) {
        return UseResult::Consume;
    }
    let pitch = sound_pitch(ctx.world);
    host.effects.play_sound(
        ctx.world,
        view.position,
        "minecraft:entity.parrot.eat",
        SOUND_NEUTRAL,
        1.,
        pitch,
    );
    let success = ctx
        .world
        .random_double()
        .is_some_and(|roll| roll < host.laying.settings.chance)
        && set_remaining(parrot, host.laying.settings.egg_time());
    let feedback = if success {
        "minecraft:happy_villager"
    } else {
        "minecraft:smoke"
    };
    host.effects
        .particles(ctx.world, feedback, view.position, spread, 0., 10);
    UseResult::Consume
}

fn sound_pitch(world: World<'_>) -> f32 {
    1. + (world.random_float().unwrap_or_default() - world.random_float().unwrap_or_default()) * 0.2
}

pub(super) fn tick(world: World<'_>, parrot: Entity<'_>) {
    let due = remaining(parrot);
    if due > 1 {
        set_remaining(parrot, due - 1);
    } else if due == 1 {
        let _ = lay(world, parrot);
    }
}

fn lay(world: World<'_>, parrot: Entity<'_>) -> Option<()> {
    let host = HOST.get()?;
    let position = parrot.view()?.position;
    let variant = host.hatch.variant(parrot, VARIANT)?;
    let variant = variant.strip_prefix("minecraft:").unwrap_or(&variant);
    let original = COLORS.iter().position(|&name| name == variant)?;
    let pitch = sound_pitch(world);
    let index = if world.random_int(2)? == 0 {
        original
    } else {
        usize::try_from(world.random_int(COLORS.len() as i32)?).ok()?
    };
    let stack = egg_stack(u8::try_from(index).ok()?)?;
    if !set_remaining(parrot, 0) {
        return None;
    }
    host.laying.drops.spawn(world, position, [0.; 3], &stack)?;
    host.effects.play_sound(
        world,
        position,
        "quark:entity.parrot.egg",
        SOUND_NEUTRAL,
        1.,
        pitch,
    );
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_and_native_parrot_egg_time_options_are_preserved() {
        for (raw, ticks, chance) in [
            (r#"{}"#, 12_000, 0.05),
            (r#"{"enabled":true,"chance":1.0,"egg_time":80}"#, 80, 1.0),
            (r#"{"chance":0.5,"eggTime":60}"#, 60, 0.5),
        ] {
            let config: Settings = serde_json::from_str(raw).unwrap();
            assert_eq!(config.egg_time(), ticks);
            assert_eq!(config.chance, chance);
        }
        let raw = r#"{"egg_time":80,"eggTime":60,"chance":0.25}"#;
        let config: Settings = serde_json::from_str(raw).unwrap();
        assert_eq!(config.egg_time(), 60);
        assert_eq!(config.chance, 0.25);
    }

    #[test]
    fn released_egg_time_rejects_invalid_types_without_relaxing_legacy_validation() {
        for raw in [
            r#"{"eggTime":"60"}"#,
            r#"{"eggTime":null}"#,
            r#"{"egg_time":"60"}"#,
            r#"{"egg_time":10,"egg_time":20}"#,
        ] {
            assert!(serde_json::from_str::<Settings>(raw).is_err());
        }
    }
}
