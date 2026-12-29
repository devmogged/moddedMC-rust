//! Quark 4.1-490 GrabChickensModule and PatTheDogsModule.
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, abi,
    content::{Content, World, WorldExtension},
    effects::{self, Effects},
    entities::{self, ENTITY_ALIVE, Entities, EntitiesExtension, Entity},
    interaction::{UseMob, UseResult},
    mobs::{self, Mobs, MobsExtension, TameFamily},
};
use serde::Deserialize;

const CHICKEN: &str = "minecraft:chicken";
const HEAD: u32 = 39;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Grab {
    needs_no_helmet: bool,
    #[serde(deserialize_with = "grab_slowness_level")]
    slowness_level: u8,
}

// The released signed level only applies Slowness when positive. Preserve
// valid negative disable values without losing the other Grab settings.
fn grab_slowness_level<'de, D>(deserializer: D) -> Result<u8, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let level = i32::deserialize(deserializer)?;
    u8::try_from(level.max(0)).map_err(serde::de::Error::custom)
}

impl Default for Grab {
    fn default() -> Self {
        Self {
            needs_no_helmet: true,
            slowness_level: 1,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Pet {
    pet_all_mobs: bool,
    pettable_allowlist: Vec<String>,
    pettable_denylist: Vec<String>,
}

impl Default for Pet {
    fn default() -> Self {
        Self {
            pet_all_mobs: false,
            pettable_allowlist: Vec::new(),
            pettable_denylist: [
                "minecraft:ender_dragon",
                "minecraft:wither",
                "minecraft:armor_stand",
            ]
            .map(String::from)
            .into(),
        }
    }
}

fn config<T: for<'de> Deserialize<'de> + Default>(file: &str) -> Option<T> {
    let data = std::fs::read(moddedmc_api::data_dir().join(file))
        .ok()
        .and_then(|raw| serde_json::from_slice::<serde_json::Value>(&raw).ok())
        .unwrap_or_default();
    (data["enabled"] != false).then(|| serde_json::from_value(data).unwrap_or_default())
}

struct Host {
    grab: Option<Grab>,
    pet: Option<Pet>,
    entities: Entities,
    mobs: Mobs,
    effects: Effects,
}

static HOST: OnceLock<Host> = OnceLock::new();

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    let grab = config("grab-chickens.json");
    let pet = config("pat-the-dogs.json");
    if grab.is_none() && pet.is_none() {
        return Ok(());
    }
    let entities = entities::require()?;
    entities.require_registry_id()?;
    let effects = effects::require()?;
    let mobs = mobs::require()?;
    mobs.require_extension(MobsExtension::Taming)?;
    if grab.is_some() {
        for extension in [
            EntitiesExtension::Players,
            EntitiesExtension::Movement,
            EntitiesExtension::PlayerInventory,
            EntitiesExtension::WaterContact,
            EntitiesExtension::RidingQueries,
        ] {
            entities.require_extension(extension)?;
        }
        mobs.require_extension(MobsExtension::AgeAndBreeding)?;
        effects.require_effect_flags()?;
    }
    if pet.is_some() {
        entities.require_extension(EntitiesExtension::Senses)?;
        entities.require_extension(EntitiesExtension::PlayerInventory)?;
        entities.require_extension(EntitiesExtension::PlayerFlight)?;
        mobs.require_extension(MobsExtension::TameStatus)?;
        content.require_extension(WorldExtension::GameTime)?;
        content.require_extension(WorldExtension::RandomDistributions)?;
    }
    let _ = HOST.set(Host {
        grab,
        pet,
        entities,
        mobs,
        effects,
    });
    Ok(())
}

pub(crate) fn enabled() -> bool {
    HOST.get().is_some()
}

impl Grab {
    fn can_carry(&self, player: Entity<'_>) -> bool {
        (!self.needs_no_helmet || player.player_inventory_item(HEAD).is_none())
            && matches!(player.water_contact(), Some((_, false, _)))
    }
}

impl Host {
    fn is_chicken(&self, mob: Entity<'_>) -> bool {
        mob.registry_id() == CHICKEN && self.mobs.kind(mob).is_none()
    }

    fn carrying(&self, world: World<'_>, player: Entity<'_>, release: bool) -> bool {
        let mut carrying = false;
        for id in self.mobs.passengers(player) {
            self.entities.with_entity(world, id, |passenger| {
                if self.is_chicken(passenger) {
                    carrying = true;
                    if release {
                        passenger.stop_riding();
                    }
                }
            });
        }
        carrying
    }
}

pub(crate) fn tick(world: World<'_>) {
    let Some(host) = HOST.get() else { return };
    let Some(grab) = &host.grab else { return };
    for id in host.entities.players(world) {
        host.entities.with_entity(world, id, |player| {
            if !host.carrying(world, player, false) {
                return;
            }
            if !grab.can_carry(player) {
                for passenger in host.mobs.passengers(player) {
                    host.entities
                        .with_entity(world, passenger, |e| e.stop_riding());
                }
                return;
            }
            let effect = |kind, amplifier| {
                host.effects
                    .add_effect_with_flags(player, kind, 5, amplifier, true, false, false);
            };
            effect("minecraft:slow_falling", 0);
            if grab.slowness_level > 0 {
                effect("minecraft:slowness", grab.slowness_level - 1);
            }
        });
    }
}

// The released pet event reads the real main hand even for an offhand click.
// A borrowed actual player and both inventory extensions are required above.
fn empty_selected_main_hand(player: Entity<'_>) -> bool {
    let Some(slot) = player.player_selected_slot().filter(|slot| *slot < 9) else {
        return false;
    };
    player.player_inventory_item(slot).is_none() && player.player_selected_slot() == Some(slot)
}

pub(crate) fn interact(args: &mut UseMob<'_>) -> UseResult {
    let (Some(host), Some(player), Some(target)) = (HOST.get(), args.player, args.mob) else {
        return UseResult::Pass;
    };
    if target.flags() & ENTITY_ALIVE == 0 {
        return UseResult::Pass;
    }
    if !args.main_hand {
        // PatTheDogs cancels both hands for an ordinary Wolf when crouching
        // with an empty main hand. Only the main hand plays pet feedback.
        // Do not consume, damage or otherwise mutate the offered offhand.
        if args.sneaking
            && host.pet.is_some()
            && target.registry_id() == "minecraft:wolf"
            && host.mobs.kind(target).is_none()
            && empty_selected_main_hand(player)
        {
            return UseResult::Consume;
        }
        return UseResult::Pass;
    }
    if args.stack.count() != 0 {
        return UseResult::Pass;
    }
    if args.sneaking {
        if let Some(config) = &host.pet {
            return pet(host, config, args.world, target);
        }
    } else if let Some(grab) = &host.grab
        && (host.carrying(args.world, player, true)
            || (host.is_chicken(target)
                && grab.can_carry(player)
                && host.mobs.age(target).is_some_and(|age| age >= 0)
                && target.start_riding(player.id(), false)))
    {
        return UseResult::Consume;
    }
    UseResult::Pass
}

fn player_sound(uuid: [u8; 16], listed: bool) -> Option<&'static str> {
    Some(match u128::from_be_bytes(uuid) {
        0xa2ce9382_2518_4752_87b2_c6a5c97f173e => "quark:pet.device",
        0x29a10dc6_a201_4993_80d8_c847212bc92b
        | 0xd30d8e38_6f93_4d96_968d_dd6ec5596941
        | 0x23a6dcbe_b222_4ddc_815b_9ebff5076530 => "quark:pet.neko",
        0xd475af59_d73c_42be_90ed_f1a78f10d452 => "quark:pet.slime",
        0x458391f5_6303_4649_b416_e4c0d18f837a => "quark:pet.wire",
        _ if listed => "minecraft:entity.player.breath",
        _ => return None,
    })
}

fn pet(host: &Host, config: &Pet, world: World<'_>, mob: Entity<'_>) -> UseResult {
    let kind = host.mobs.kind(mob).unwrap_or_else(|| mob.registry_id());
    if matches!(kind, "quark:shiba" | "quark:foxhound") {
        // Their owner callback keeps the affection state with the dog.
        return UseResult::Pass;
    }
    let Some(view) = mob.view() else {
        return UseResult::Pass;
    };
    let [x, mut y, z] = view.position;
    let wolf = kind == "minecraft:wolf";
    let player = kind == "minecraft:player";
    let (sound, pitch) = if wolf {
        if host.mobs.tame_status(mob, TameFamily::TamableAnimal) != Some(true)
            || world.game_time().unwrap_or_default() <= 20
        {
            return UseResult::Consume;
        }
        (
            Some("minecraft:entity.wolf.whine"),
            0.5 + world.random_float().unwrap_or_default() * 0.5,
        )
    } else {
        let listed = config.pettable_allowlist.iter().any(|id| id == kind);
        if !(config.pet_all_mobs || player || listed)
            || config.pettable_denylist.iter().any(|id| id == kind)
        {
            return UseResult::Pass;
        }
        let (sound, center) = if player {
            let Some(sound) = host
                .mobs
                .uuid(mob)
                .and_then(|uuid| player_sound(uuid, listed))
            else {
                return UseResult::Pass;
            };
            (Some(sound), 1.)
        } else {
            pet_sound(kind)
        };
        y += mob.eye_height().unwrap_or_default();
        (
            sound,
            center + (world.random_float().unwrap_or_default() - 0.5) * 0.5,
        )
    };
    host.effects
        .particles(world, "minecraft:heart", [x, y + 0.5, z], [0.; 3], 0.1, 1);
    if let Some(sound) = sound {
        host.effects.play_sound(
            world,
            view.position,
            sound,
            if player {
                abi::SOUND_PLAYERS
            } else {
                abi::SOUND_NEUTRAL
            },
            1.,
            pitch,
        );
    }
    UseResult::Consume
}

fn pet_sound(kind: &str) -> (Option<&'static str>, f32) {
    let sound = match kind {
        "minecraft:axolotl" => "minecraft:entity.axolotl.splash",
        "minecraft:cat" | "minecraft:ocelot" => "minecraft:entity.cat.purreow",
        CHICKEN => "minecraft:entity.chicken.ambient",
        "minecraft:cow" | "minecraft:mooshroom" => {
            return (Some("minecraft:entity.cow.ambient"), 1.2);
        }
        "minecraft:horse"
        | "minecraft:donkey"
        | "minecraft:mule"
        | "minecraft:llama"
        | "minecraft:trader_llama"
        | "minecraft:camel"
        | "minecraft:skeleton_horse"
        | "minecraft:zombie_horse" => "minecraft:entity.horse.ambient",
        "minecraft:cod"
        | "minecraft:salmon"
        | "minecraft:pufferfish"
        | "minecraft:tropical_fish" => "minecraft:entity.fish.swim",
        "minecraft:fox" => "minecraft:entity.fox.sleep",
        "minecraft:glow_squid" => return (Some("minecraft:entity.glow_squid.squirt"), 1.2),
        "minecraft:squid" => return (Some("minecraft:entity.squid.squirt"), 1.2),
        "minecraft:parrot" => "minecraft:entity.parrot.ambient",
        "minecraft:pig" => "minecraft:entity.pig.ambient",
        "minecraft:rabbit" => "minecraft:entity.rabbit.ambient",
        "minecraft:sheep" => "minecraft:entity.sheep.ambient",
        "minecraft:strider" => "minecraft:entity.strider.happy",
        "minecraft:turtle" => "minecraft:entity.turtle.ambient_land",
        _ => return (None, 1.),
    };
    (Some(sound), 1.)
}

#[cfg(test)]
mod grab_config_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn nonpositive_grab_slowness_disables_without_resetting_other_options() {
        for level in [i32::MIN, -12, -1, 0] {
            let config: Grab =
                serde_json::from_value(json!({"slownessLevel": level, "needsNoHelmet": false}))
                    .unwrap();
            assert_eq!(config.slowness_level, 0);
            assert!(!config.needs_no_helmet);
        }
    }

    #[test]
    fn previous_supported_levels_and_invalid_values_keep_their_policy() {
        let default: Grab = serde_json::from_value(json!({})).unwrap();
        assert_eq!(default.slowness_level, 1);
        assert!(default.needs_no_helmet);
        for level in [1_u8, 2, u8::MAX] {
            let config: Grab = serde_json::from_value(json!({"slownessLevel": level})).unwrap();
            assert_eq!(config.slowness_level, level);
        }
        for invalid in [
            json!(256),
            json!(-2147483649_i64),
            json!(1.5),
            json!("0"),
            json!(null),
        ] {
            assert!(serde_json::from_value::<Grab>(json!({"slownessLevel": invalid})).is_err());
        }
    }
}
