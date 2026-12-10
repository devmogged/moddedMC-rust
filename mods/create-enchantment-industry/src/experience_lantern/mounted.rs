//! Fabric ExperienceLanternMovementBehaviour and its mounted storage transfer.
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, abi,
    content::World,
    interaction::{self, PlayerExperienceTransaction},
    services::create_mounted_fluid_actors::{self, Actors, MountedFluidActor, MountedFluids},
};

use super::{EFFECTS, ENTITIES, EXPERIENCE, ID, MOBS, XP, fluid_config, pull_at};

static ACTORS: OnceLock<Actors> = OnceLock::new();
static XP_TRANSACTION: OnceLock<PlayerExperienceTransaction> = OnceLock::new();

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = ACTORS.set(create_mounted_fluid_actors::require()?);
    let _ = XP_TRANSACTION.set(interaction::require_player_experience_transaction()?);
    Ok(())
}

pub(super) fn register() -> Result<(), RegistrationError> {
    if ACTORS
        .get()
        .is_some_and(|actors| actors.declare::<Lantern>(ID))
    {
        Ok(())
    } else {
        Err(RegistrationError::InvalidDefinition)
    }
}

struct Lantern;

impl MountedFluidActor for Lantern {
    fn tick(world: World<'_>, _state: u32, center: [f64; 3], mut fluids: MountedFluids<'_>) {
        let (Some(entities), Some(xp), Some(transaction), Some(mobs), Some(effects)) = (
            ENTITIES.get(),
            EXPERIENCE.get(),
            XP_TRANSACTION.get(),
            MOBS.get(),
            EFFECTS.get(),
        ) else {
            return;
        };
        let config = fluid_config::get().lantern;
        if world.game_time().is_some_and(|time| time % 10 == 0) {
            let min = center.map(|v| v - 1.);
            let max = center.map(|v| v + 1.);
            let ids = entities.entities_matching(
                world,
                min,
                max,
                0,
                moddedmc_api::entities::ENTITY_HANGING
                    | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
            );
            for &id in &ids {
                entities.with_entity(world, id, |entity| {
                    if entity.flags() & abi::ENTITY_ALIVE == 0
                        || !matches!(mobs.game_mode(entity), Some(0..=2))
                    {
                        return;
                    }
                    let Some(player) = entity.as_player() else {
                        return;
                    };
                    let Some(balance) = xp.balance(&player) else {
                        return;
                    };
                    let offered = (balance.max(0) as u32).min(config.drain_rate);
                    let accepted = fluids.insert(XP, offered, true);
                    if accepted > 0 {
                        transaction.compare_with(&player, balance, -(accepted as i32), || {
                            fluids.insert(XP, accepted, false) == accepted
                        });
                    }
                });
            }
            for id in ids {
                let refund = entities.with_entity(world, id, |entity| {
                    let expected = effects.experience_orb_snapshot(entity)?;
                    let offered = expected.total.min(u64::from(u32::MAX)) as u32;
                    let accepted = fluids.insert(XP, offered, true);
                    let position = entity.view()?.position;
                    if accepted == 0
                        || !effects.debit_experience_orb(entity, expected, u64::from(accepted))
                    {
                        return None;
                    }
                    let remaining = accepted - fluids.insert(XP, accepted, false);
                    (remaining > 0).then_some((position, remaining))
                });
                if let Some(Some((position, remaining))) = refund
                    && mobs.award_experience(world, position, remaining) != Some(true)
                {
                    moddedmc_api::error("Experience Lantern failed to restore debited orb XP");
                }
            }
        }
        if config.pull {
            pull_at(world, center, *entities, false);
        }
    }
}
