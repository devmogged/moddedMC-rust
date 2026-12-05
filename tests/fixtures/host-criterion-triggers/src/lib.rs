use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry,
    content::World,
    entities::{self, EntitiesExtension, Entity},
    mobs::{self, Mob, MobsExtension},
};

const KIND: &str = "abi_criteria:target";
const TRIGGER: &str = "abi_criteria:lethal";
const SIMPLE: &str = "abi_criteria:simple";

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        moddedmc_api::content::require()?;
        entities::require()?.require_extension(EntitiesExtension::Player)?;
        let mobs = mobs::require()?;
        for extension in [
            MobsExtension::Taming,
            MobsExtension::CriterionTriggers,
            MobsExtension::DeathSource,
            MobsExtension::ControlledProjectiles,
        ] {
            mobs.require_extension(extension)?;
        }
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let m = mobs::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        m.register_criterion_trigger(reg, TRIGGER)?;
        m.register_criterion_trigger(reg, SIMPLE)?;
        m.add_mob(
            reg,
            &Mob {
                id: KIND,
                carrier: "minecraft:cow",
                attributes: &[("minecraft:max_health", 2.0)],
            },
        )?;
        m.on_death(reg, KIND, death)?;
        reg.add_command("abi_criteria_mismatch", "Fire mismatched custom criteria", 0)?;
        reg.add_command("abi_criteria_kill", "Fire a lethal custom criterion", 1)?;
        reg.add_command("abi_criteria_environment", "Verify source-free death", 2)
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let passed = command.player.and_then(|player| {
            player.with_entity_context(|world, player| {
                let m = mobs::require().ok()?;
                if tag == 0 {
                    return Some(
                        m.fire_criterion_trigger(player, TRIGGER, r#"{"damage":"wrong"}"#)
                            && m.fire_criterion_trigger(player, SIMPLE, "{}")
                            && !m.fire_criterion_trigger(player, "abi_criteria:unknown", "{}")
                            && !m.fire_criterion_trigger(player, TRIGGER, "[]")
                    );
                }
                let es = entities::require().ok()?;
                let mut position = player.view()?.position;
                position[0] += 2.0;
                let victim = m.spawn(world, KIND, position)?;
                if tag == 2 {
                    return es.with_entity(world, victim, |victim| {
                        m.death_source(victim).is_none() && victim.hurt("minecraft:generic", 100.0)
                    });
                }
                position[0] += 2.0;
                let direct = m.spawn(world, KIND, position)?;
                es.with_entity(world, direct, |direct| {
                    es.with_entity(world, victim, |victim| {
                        m.death_source(victim).is_none()
                            && m.hurt_from(victim, direct, player, "minecraft:arrow", 100.0)
                                == Some(true)
                    })
                }).flatten()
            })
        }).flatten().unwrap_or(false);
        moddedmc_api::info(&format!("abi criteria command {tag} passed={passed}"));
        i32::from(passed)
    }
}

fn death(world: World<'_>, victim: Entity<'_>) {
    let Ok(m) = mobs::require() else { return };
    let Some(source) = m.death_source(victim) else { return };
    if source.damage_type == "minecraft:generic" {
        let passed = source.direct.is_none() && source.causing.is_none();
        moddedmc_api::info(&format!("abi criteria environment passed={passed}"));
        return;
    }
    let passed = source.damage_type == "minecraft:arrow"
        && source.direct.is_some()
        && source.direct != source.causing
        && entities::require().ok().is_some_and(|es| {
            let direct = source.direct.and_then(|id| {
                es.with_entity(world, id, |entity| m.kind(entity) == Some(KIND))
            }) == Some(true);
            direct && source.causing.and_then(|id| {
                es.with_entity(world, id, |player| {
                    m.fire_criterion_trigger(player, TRIGGER, r#"{"damage":"minecraft:arrow"}"#)
                })
            }) == Some(true)
        });
    moddedmc_api::info(&format!("abi criteria lethal passed={passed}"));
}

moddedmc_api::export_mod!(Fixture);
