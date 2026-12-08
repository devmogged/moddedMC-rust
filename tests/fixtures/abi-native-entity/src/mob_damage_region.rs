use std::sync::OnceLock;

use moddedmc_api::{
    Command, RegistrationError, Registry,
    abi::MultipartRegion,
    content::World,
    entities::{self, Entity},
    mob_ai::{self, MobDamageRegion},
    mobs::{self, Mob},
};

const PROBE: &str = "abi_native_entity:region_probe";
static REGION: OnceLock<MobDamageRegion> = OnceLock::new();

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let Ok(region) = mob_ai::require_damage_region() else {
        return Ok(());
    };
    assert_eq!(region.hit_region(), None);
    let _ = REGION.set(region);
    let unavailable = RegistrationError::InvalidDefinition;
    let mobs = mobs::require().map_err(|_| unavailable)?;
    mobs.add_mob(
        registry,
        &Mob {
            id: PROBE,
            carrier: "minecraft:chicken",
            attributes: &[],
        },
    )?;
    let ai = mob_ai::require().map_err(|_| unavailable)?;
    ai.on_hurt(registry, PROBE, hurt)?;
    ai.on_hurt_final(registry, PROBE, final_hurt)?;
    registry.add_command("abi_mob_region_spawn", "Spawn a multipart living probe", 12)
}

pub fn spawn(command: Command<'_>) -> bool {
    let (Some(player), Ok(mobs), Ok(entities)) =
        (command.player, mobs::require(), entities::require())
    else {
        return false;
    };
    player
        .with_entity_context(|world, _| {
            let id = mobs.spawn(world, PROBE, [1029.5, 300.0, 1025.5])?;
            entities.with_entity(world, id, |entity| {
                mobs.set_multipart_regions(
                    entity,
                    &[
                        MultipartRegion {
                            min: [-0.5, 0.0, -0.4],
                            max: [0.5, 1.0, 0.4],
                            damage_multiplier: 1.0,
                        },
                        MultipartRegion {
                            min: [-0.5, 1.5, -0.4],
                            max: [0.5, 2.5, 0.4],
                            damage_multiplier: 1.0,
                        },
                    ],
                )
            })
        })
        .flatten()
        .is_some_and(|ready| {
            if ready {
                moddedmc_api::info("abi_mob_region probe ready");
            }
            ready
        })
}

fn hurt(_: World<'_>, _: Entity<'_>, kind: &str, _: f32) -> bool {
    let region = REGION.get().and_then(|region| region.hit_region());
    moddedmc_api::info(&format!("abi_mob_region incoming {kind} {region:?}"));
    region != Some(1)
}

fn final_hurt(_: World<'_>, _: Entity<'_>, _: &str, amount: f32, _: bool, _: f32) -> f32 {
    let region = REGION.get().and_then(|region| region.hit_region());
    moddedmc_api::info(&format!("abi_mob_region final {region:?}"));
    amount
}
