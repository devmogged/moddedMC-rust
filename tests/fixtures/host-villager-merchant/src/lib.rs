use std::sync::Mutex;

use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry, content,
    entities::{self, EntitiesExtension},
    mobs::{self, MobsExtension},
};

struct Fixture;
static VILLAGER: Mutex<Option<[u8; 16]>> = Mutex::new(None);

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?;
        let entities = entities::require()?;
        entities.require_extension(EntitiesExtension::Player)?;
        entities.require_extension(EntitiesExtension::Movement)?;
        let mobs = mobs::require()?;
        mobs.require_extension(MobsExtension::Taming)?;
        mobs.require_extension(MobsExtension::Trading)?;
        mobs.require_extension(MobsExtension::VillagerMerchant)?;
        mobs.require_extension(MobsExtension::VillagerSavedMerchant)?;
        mobs::require_storage()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        reg.add_command("abi_merchant_spawn", "Create a novice merchant", 0)?;
        reg.add_command("abi_merchant_open", "Open the native merchant", 1)?;
        reg.add_command("abi_merchant_cycle", "Cycle current merchant offers", 2)?;
        reg.add_command("abi_merchant_closed", "Reject cycling a closed merchant", 3)?;
        reg.add_command("abi_merchant_saved", "Generate stored villager offers", 4)?;
        moddedmc_api::info("abi merchant ready");
        Ok(())
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let passed = run(tag, command).unwrap_or(false);
        moddedmc_api::info(&format!("abi merchant operation {tag} passed={passed}"));
        i32::from(passed)
    }
}

fn run(tag: u64, command: Command<'_>) -> Option<bool> {
    let player = command.player?;
    let mobs = mobs::require().ok()?;
    let entities = entities::require().ok()?;
    player.with_entity_context(|world, player| {
        if tag == 0 {
            let Some(id) = mobs.spawn(world, "minecraft:villager", [3005.5, 300., 3005.5]) else {
                return false;
            };
            return entities
                .with_entity(world, id, |mob| {
                    let Some(uuid) = mobs.uuid(mob) else {
                        return false;
                    };
                    *VILLAGER.lock().unwrap_or_else(|e| e.into_inner()) = Some(uuid);
                    !mobs.villager_workstation(mob, "minecraft:not_a_block")
                        && mobs.villager_workstation(mob, "minecraft:lectern")
                        && mobs.villager_ensure_offers(mob)
                        && mobs.villager_ensure_offers(mob)
                        && !mobs.villager_advance_career(mob)
                })
                .unwrap_or(false);
        }
        let Some(uuid) = *VILLAGER.lock().unwrap_or_else(|e| e.into_inner()) else {
            return false;
        };
        let Some(id) = mobs.by_uuid(world, &uuid) else {
            return false;
        };
        entities
            .with_entity(world, id, |mob| match tag {
                1 => mobs.open_trades(mob, player, &[]),
                2 => mobs.villager_cycle_offers(mob, player),
                3 => !mobs.villager_cycle_offers(mob, player),
                4 => {
                    let Ok(storage) = mobs::require_storage() else {
                        return false;
                    };
                    let Some(before) = storage.save(mob) else {
                        return false;
                    };
                    let at = [3005.5, 300., 3005.5];
                    let Some(changed) = mobs.villager_saved_update(
                        world,
                        at,
                        &before,
                        Some("minecraft:composter"),
                        false,
                    ) else {
                        return false;
                    };
                    changed != before
                        && storage.save(mob).as_ref() == Some(&before)
                        && mobs
                            .villager_saved_update(world, at, &changed, None, false)
                            .as_ref()
                            == Some(&changed)
                        && mobs
                            .villager_saved_update(world, at, b"broken", None, false)
                            .is_none()
                }
                _ => false,
            })
            .unwrap_or(false)
    })
}

moddedmc_api::export_mod!(Fixture);
