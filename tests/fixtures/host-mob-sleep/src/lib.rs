use std::sync::Mutex;

use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry,
    abi::Pos,
    content::{self, World},
    entities::{self, EntitiesExtension, Entity},
    mobs::{self, MobsExtension},
};

struct Fixture;
static PIG: Mutex<Option<[u8; 16]>> = Mutex::new(None);
const HEAD: Pos = Pos {
    x: 3005,
    y: 300,
    z: 3005,
};
const FOOT: Pos = Pos {
    x: 3005,
    y: 300,
    z: 3006,
};
const NEAR: [f64; 3] = [3005.5, 300., 3004.5];

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?;
        let entities = entities::require()?;
        entities.require_extension(EntitiesExtension::Player)?;
        entities.require_extension(EntitiesExtension::Movement)?;
        entities.require_extension(EntitiesExtension::Damage)?;
        let mobs = mobs::require()?;
        mobs.require_extension(MobsExtension::BedSleep)?;
        mobs.require_extension(MobsExtension::VillagerWork)?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let mobs = mobs::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        mobs.on_villager_work(reg, worked)?;
        reg.add_command("abi_sleep_start", "Spawn a pig and sleep", 0)?;
        reg.add_command("abi_sleep_wake", "Wake and release the bed", 1)?;
        reg.add_command("abi_sleep_damage", "Wake on damage", 2)?;
        reg.add_command("abi_sleep_again", "Sleep again", 3)?;
        reg.add_command("abi_sleep_day", "Check daylight wake", 4)?;
        moddedmc_api::info("abi sleep ready");
        Ok(())
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let passed = run(tag, command).unwrap_or(false);
        moddedmc_api::info(&format!("abi sleep operation {tag} passed={passed}"));
        i32::from(passed)
    }
}

fn worked(_world: World<'_>, _villager: Entity<'_>, restocked: bool) {
    moddedmc_api::info(&format!("abi villager work restocked={restocked}"));
}

fn occupied(world: World<'_>, value: bool) -> Option<bool> {
    let content = content::require().ok()?;
    let mut actual = [0; 2];
    let expected = [
        content.state(&format!(
            "minecraft:red_bed[facing=north,part=head,occupied={value}]"
        ))?,
        content.state(&format!(
            "minecraft:red_bed[facing=north,part=foot,occupied={value}]"
        ))?,
    ];
    Some(world.read(&[HEAD, FOOT], &mut actual) && actual == expected)
}

fn run(tag: u64, command: Command<'_>) -> Option<bool> {
    let player = command.player?;
    let mobs = mobs::require().ok()?;
    let entities = entities::require().ok()?;
    player.with_entity_context(|world, player| {
        if tag == 0 {
            let Some(id) = mobs.spawn(world, "minecraft:pig", NEAR) else {
                return false;
            };
            return entities
                .with_entity(world, id, |mob| {
                    *PIG.lock().unwrap_or_else(|e| e.into_inner()) = mobs.uuid(mob);
                    mobs.mob_sleeping(player).is_none()
                        && !mobs.start_bed_sleep(player, HEAD)
                        && !mobs.start_bed_sleep(mob, FOOT)
                        && mobs.mob_sleeping(mob) == Some(false)
                        && mobs.start_bed_sleep(mob, HEAD)
                        && !mobs.start_bed_sleep(mob, HEAD)
                        && mobs.mob_sleeping(mob) == Some(true)
                        && occupied(world, true) == Some(true)
                })
                .unwrap_or(false);
        }
        let Some(uuid) = *PIG.lock().unwrap_or_else(|e| e.into_inner()) else {
            return false;
        };
        let Some(id) = mobs.by_uuid(world, &uuid) else {
            return false;
        };
        entities
            .with_entity(world, id, |mob| match tag {
                1 => {
                    mobs.stop_bed_sleep(mob)
                        && !mobs.stop_bed_sleep(mob)
                        && mobs.mob_sleeping(mob) == Some(false)
                        && occupied(world, false) == Some(true)
                }
                2 | 3 => {
                    mob.set_position(NEAR);
                    if !mobs.start_bed_sleep(mob, HEAD) || occupied(world, true) != Some(true) {
                        return false;
                    }
                    tag == 3
                        || (mob.hurt("minecraft:generic", 1.)
                            && mobs.mob_sleeping(mob) == Some(false)
                            && occupied(world, false) == Some(true))
                }
                4 => {
                    mobs.mob_sleeping(mob) == Some(false)
                        && occupied(world, false) == Some(true)
                        && !mobs.start_bed_sleep(mob, HEAD)
                }
                _ => false,
            })
            .unwrap_or(false)
    })
}

moddedmc_api::export_mod!(Fixture);
