use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry,
    content::World,
    effects::{self, EffectCategory, EffectInstance, EffectModifier, EffectModifierOperation},
    entities::{self, EntitiesExtension, Entity},
};
use std::sync::atomic::{AtomicU32, Ordering};

const SHOCK: &str = "abi_effects:shock";
const RAD: &str = "abi_effects:radiation";
static TICKS: AtomicU32 = AtomicU32::new(0);

fn shock(_: World<'_>, _: Entity<'_>, _: EffectInstance) -> bool {
    true
}

fn radiation(_: World<'_>, entity: Entity<'_>, instance: EffectInstance) -> bool {
    if entity.age().is_some() && instance.duration > 0 {
        TICKS.fetch_add(1, Ordering::Relaxed);
    }
    true
}

struct Fixture;
impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        effects::require()?.require_custom_effects()?;
        entities::require()?.require_extension(EntitiesExtension::Player)
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let effects = effects::require().unwrap();
        effects.register_custom_effect(
            reg,
            SHOCK,
            EffectCategory::Harmful,
            15453236,
            &[EffectModifier {
                attribute: "minecraft:movement_speed",
                id: SHOCK,
                amount: -100.0,
                operation: EffectModifierOperation::AddMultipliedTotal,
            }],
            shock,
        )?;
        effects.register_custom_effect(
            reg,
            RAD,
            EffectCategory::Harmful,
            0x48f542,
            &[],
            radiation,
        )?;
        reg.add_command("abi_effect_start", "Apply and merge custom effects", 0)?;
        reg.add_command("abi_effect_check", "Check saved custom effects", 1)?;
        reg.add_command(
            "abi_effect_clear",
            "Remove and verify custom effect modifiers",
            2,
        )?;
        reg.add_command("abi_effect_short", "Check expiration", 3)?;
        reg.add_command("abi_effect_expired", "Check expired effects", 4)?;
        reg.add_command(
            "abi_effect_cure_start",
            "Apply effects before native cure",
            5,
        )?;
        reg.add_command("abi_effect_cured", "Check native cure", 6)
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let passed = command.player.and_then(|player| player.with_entity_context(|_, entity| {
            let effects = effects::require().unwrap();
            let speed = || entity.attribute_value("minecraft:movement_speed").unwrap_or(-1.0);
            let apply = |id, duration, amp| effects.add_effect_with_flags(entity, id, duration, amp, false, false, true);
            let get = |id| effects.effect_instance(entity, id);
            let absent = |id| get(id).is_none();
            match tag {
                0 | 5 => apply(SHOCK, 1200, 0)
                    && apply(RAD, 1200, 0) && apply(RAD, 100, 2)
                    && get(RAD).is_some_and(|e| e.amplifier == 2 && e.duration == 100)
                    && speed() == 0.0
                    && effects.has_effect(entity, SHOCK) == Some(true)
                    && effects.active_effects(entity).is_some_and(|entries| {
                        entries.iter().any(|(category, id)| *category == 1 && id == SHOCK)
                            && entries.iter().any(|(category, id)| *category == 1 && id == RAD)
                    }),
                1 => {
                    let rad = get(RAD);
                    let shock = get(SHOCK);
                    let ticks = TICKS.load(Ordering::Relaxed);
                    moddedmc_api::info(&format!("abi effects restored rad={rad:?} shock={shock:?} ticks={ticks} speed={}", speed()));
                    rad.is_some_and(|e| e.amplifier == 0 && e.duration > 0 && e.duration < 1200)
                        && shock.is_some_and(|e| e.duration > 0 && e.duration < 1200)
                        && speed() == 0.0 && ticks > 0
                },
                2 => entity.remove_effect(SHOCK) == Some(true) && entity.remove_effect(RAD) == Some(true)
                    && absent(SHOCK) && absent(RAD) && speed() > 0.0,
                3 => apply(RAD, 20, 1) && get(RAD).is_some_and(|e| e.duration == 20),
                4 | 6 => absent(RAD) && absent(SHOCK) && speed() > 0.0,
                _ => false,
            }
        })).unwrap_or(false);
        moddedmc_api::info(&format!("abi effects tag={tag} passed={passed}"));
        i32::from(passed)
    }
}
moddedmc_api::export_mod!(Fixture, id = "abi_effects");
