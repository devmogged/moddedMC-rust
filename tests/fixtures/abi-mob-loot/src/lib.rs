use std::sync::OnceLock;

use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry, abi,
    content::{self, World},
    entities::{self, EntitiesExtension, Entity},
    mobs::{self, Mob, MobBehavior, MobHealth, MobLoot, Mobs},
    stacks::{self, ItemStacks, StacksExtension},
};

const PROBE: &str = "abi_mob_loot:probe";
const CONTROL: &str = "abi_mob_loot:control";
const DROP_TABLE: &str = "abi_mob_loot:entities/drop";
const PROBE_POSITION: [f64; 3] = [3050.5, 64.0, 3050.5];
const CONTROL_POSITION: [f64; 3] = [3060.5, 64.0, 3050.5];
const EXPLICIT_ITEM_POSITION: [f64; 3] = [3070.5, 65.0, 3050.5];
const EXPLICIT_ITEM_MOTION: [f64; 3] = [0.0, 0.1, 0.0];

static MOBS: OnceLock<Mobs> = OnceLock::new();
static LOOT: OnceLock<MobLoot> = OnceLock::new();
static HEALTH: OnceLock<MobHealth> = OnceLock::new();
static BEHAVIOR: OnceLock<MobBehavior> = OnceLock::new();
static STACKS: OnceLock<ItemStacks> = OnceLock::new();

fn death_animation(health: MobHealth, mob: Entity<'_>) {
    if !health.set_death_animation_ticks(mob, 60) {
        moddedmc_api::info("abi_mob_loot failed to extend death animation");
    }
}

fn probe_death(_world: World<'_>, mob: Entity<'_>) {
    let (Some(&loot), Some(&health)) = (LOOT.get(), HEALTH.get()) else {
        return;
    };
    death_animation(health, mob);
    if !loot.select_default(mob, DROP_TABLE) {
        moddedmc_api::info("abi_mob_loot failed to select probe table");
        return;
    }
    let flags = abi::death_drop_flags::GLOWING | abi::death_drop_flags::EXTENDED_LIFETIME;
    if loot.set_immediate_death_drop_flags(mob, flags) {
        moddedmc_api::info("abi_mob_loot probe immediate flags set");
    } else {
        moddedmc_api::info("abi_mob_loot failed to set probe immediate flags");
    }
}

fn control_death(_world: World<'_>, mob: Entity<'_>) {
    let (Some(&loot), Some(&health)) = (LOOT.get(), HEALTH.get()) else {
        return;
    };
    death_animation(health, mob);
    if loot.select_default(mob, DROP_TABLE) {
        moddedmc_api::info("abi_mob_loot control table selected");
    }
}

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?;
        let _ = MOBS.set(mobs::require()?);
        let loot = mobs::require_loot()?;
        loot.require_select_default()?;
        loot.require_immediate_death_drop_flags()?;
        let _ = LOOT.set(loot);
        let health = mobs::require_health()?;
        health.require_death_animation()?;
        let _ = HEALTH.set(health);
        let _ = BEHAVIOR.set(mobs::require_behavior()?);
        let stacks = stacks::require()?;
        stacks.require_extension(StacksExtension::SpawnWithFlags)?;
        let _ = STACKS.set(stacks);
        let entities = entities::require()?;
        entities.require_extension(EntitiesExtension::Player)?;
        entities.require_extension(EntitiesExtension::PlayerInventory)?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let mobs = MOBS.get().expect("mobs required");
        mobs.add_mob(
            reg,
            &Mob {
                id: PROBE,
                carrier: "minecraft:chicken",
                attributes: &[],
            },
        )?;
        mobs.add_mob(
            reg,
            &Mob {
                id: CONTROL,
                carrier: "minecraft:chicken",
                attributes: &[],
            },
        )?;
        let behavior = BEHAVIOR.get().expect("mob behavior required");
        behavior.set_experience_reward(reg, PROBE, 3)?;
        behavior.set_experience_reward(reg, CONTROL, 3)?;
        mobs.on_death(reg, PROBE, probe_death)?;
        mobs.on_death(reg, CONTROL, control_death)?;
        reg.add_command("abi_mob_loot_spawn", "Spawn immediate-loot probes", 0)?;
        reg.add_command(
            "abi_mob_loot_spawn_item",
            "Spawn an extended-lifetime item",
            1,
        )?;
        moddedmc_api::info("abi_mob_loot ready");
        Ok(())
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let Some(player) = command.player else {
            return 0;
        };
        match tag {
            0 => {
                let Some(&mobs) = MOBS.get() else {
                    return 0;
                };
                let spawned = player
                    .with_entity_context(|world, _| {
                        mobs.spawn(world, PROBE, PROBE_POSITION).is_some()
                            && mobs.spawn(world, CONTROL, CONTROL_POSITION).is_some()
                    })
                    .unwrap_or(false);
                if spawned {
                    moddedmc_api::info("abi_mob_loot probes spawned");
                }
                i32::from(spawned)
            }
            1 => {
                let Some(&stacks) = STACKS.get() else {
                    return 0;
                };
                let spawned = player
                    .with_entity_context(|world, entity| {
                        let Some(stack) = entity.player_inventory_stack(0) else {
                            return false;
                        };
                        stacks
                            .spawn_with_flags(
                                world,
                                EXPLICIT_ITEM_POSITION,
                                EXPLICIT_ITEM_MOTION,
                                &stack,
                                abi::item_entity_flags::EXTENDED_LIFETIME,
                            )
                            .is_some()
                    })
                    .unwrap_or(false);
                if spawned {
                    moddedmc_api::info("abi_mob_loot explicit item spawned");
                }
                i32::from(spawned)
            }
            _ => 0,
        }
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_mob_loot");
