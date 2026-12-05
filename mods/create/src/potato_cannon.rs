//! Create 6.0.10's data-driven Potato Cannon.

mod ammo;
mod fire;
mod flight;
mod impact;
mod projectile;
mod projectile_type;
mod projectile_types;
mod visuals;

use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    mobs::{self, EffectProjectileContact, Mobs, MobsExtension, MonsterCategory},
    native_entity::{Event, Phase},
};

use crate::ITEMS;
pub(crate) use fire::{tick, use_item};
use projectile::{Flight, Step};

pub(crate) const ID: &str = "create:potato_cannon";
const DURABILITY: u16 = 100;
static MOBS: OnceLock<Mobs> = OnceLock::new();
static MONSTERS: OnceLock<MonsterCategory> = OnceLock::new();

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let mobs = mobs::require()?;
    mobs.require_extension(MobsExtension::EffectProjectileContact)?;
    mobs.require_extension(MobsExtension::ProjectileImpactActions)?;
    moddedmc_api::content::require()?.require_can_survive()?;
    moddedmc_api::native_entity::require()?.require_player_journaled_spawn()?;
    moddedmc_api::stacks::require()?.require_damage()?;
    let effects = moddedmc_api::effects::require()?;
    effects.require_particle_options()?;
    effects.require_projectile_owner()?;
    visuals::require()?;
    let _ = MONSTERS.set(mobs::require_monster_category()?);
    let _ = MOBS.set(mobs);
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let items = ITEMS.get().ok_or(RegistrationError::InvalidDefinition)?;
    items.add_item(
        registry,
        &moddedmc_api::items::Item {
            id: ID,
            display_name: "Potato Cannon",
            carrier: "minecraft:stick",
            model: "create:item/potato_cannon",
        },
    )?;
    items.item_durability(registry, ID, DURABILITY)
}

pub(crate) fn actor_event(event: &Event<'_>, bytes: &[u8]) -> Option<bool> {
    let mut projectile = Flight::decode(bytes)?;
    if matches!(event.phase, Phase::Removed | Phase::Unloaded) {
        visuals::remove(event);
        return Some(true);
    }
    if event.phase == Phase::Used {
        return Some(false);
    }

    let mobs = *MOBS.get()?;
    let ty = projectile_types::by_id(&projectile.projectile_type)?;
    let entity = event.actor.entity;
    let position = if event.phase == Phase::Tick {
        if !fire::spawn_siblings(event.world, mobs, &mut projectile, entity.view()?.position) {
            event.actor.set_data(&projectile.encode()?);
            return Some(true);
        }
        match projectile.step(event, mobs, &ty)? {
            Step::Flying(position) | Step::Stuck(position) => position,
            Step::Pop(position) => {
                impact::pop(event, &projectile.item, position);
                entity.discard();
                return Some(true);
            }
            Step::Contact(EffectProjectileContact::Entity { position, target }) => {
                if !impact::entity_contact(event, mobs, &mut projectile, &ty, target, position) {
                    entity.discard();
                    return Some(true);
                }
                position
            }
            Step::Contact(EffectProjectileContact::Block {
                position,
                block_face,
            }) => {
                impact::block_contact(mobs, event, &projectile, &ty, position, block_face);
                entity.discard();
                return Some(true);
            }
            Step::Contact(EffectProjectileContact::Miss(position)) => position,
        }
    } else {
        entity.view()?.position
    };
    if event.phase == Phase::Tick && !event.actor.set_data(&projectile.encode()?) {
        entity.discard();
        return Some(false);
    }
    visuals::update(event, &projectile, &ty.render_mode, position);
    Some(true)
}
