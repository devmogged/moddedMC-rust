//! The parent transition for mod goals that produce an egg or a delayed birth.
use std::sync::Arc;

use moddedmc_api::abi::{self, EntityRef, Reg, Str, code};
use pumpkin_core::entity::{EntityBase, experience_orb::ExperienceOrbEntity, living::LivingEntity};
use pumpkin_data::statistic::{CustomStatistic, StatisticCategory};

use crate::{content::entity, mobs};

#[derive(Clone, Copy)]
pub(super) enum Mode {
    Birth {
        priority: u8,
        speed: f64,
        carrier: bool,
    },
    Custom,
}

pub static CUSTOM_BREEDING: abi::CustomBreedingV1 = abi::CustomBreedingV1 {
    size: size_of::<abi::CustomBreedingV1>(),
    enable,
    finish_pair,
};

unsafe extern "C" fn enable(reg: Reg, kind: Str) -> i32 {
    // SAFETY: the registration and kind are borrowed for the call.
    unsafe { stage(reg, kind, Mode::Custom) }
}

pub(super) unsafe fn stage(reg: Reg, kind: Str, mode: Mode) -> i32 {
    // SAFETY: the registration and kind are borrowed for the call.
    let Some(ai) = (unsafe { super::staged(reg, kind) }) else {
        return code::INVALID_DEFINITION;
    };
    // SAFETY: the kind is borrowed for the call.
    let kind = unsafe { kind.str() };
    if ai.breeding.is_some()
        || super::types()
            .get(kind)
            .is_some_and(|ai| ai.breeding.is_some())
    {
        return code::DUPLICATE_ID;
    }
    ai.breeding = Some(mode);
    code::OK
}

fn ready(base: &dyn EntityBase) -> bool {
    base.get_living_entity().is_some_and(LivingEntity::is_alive)
        && base.is_in_love()
        && base.is_breeding_ready()
}

unsafe extern "C" fn finish_pair(first: EntityRef, second: EntityRef, xp: u8) -> bool {
    // SAFETY: both entities are live for the callback.
    let (Some(parent), Some(mate)) = (unsafe { (entity(first), entity(second)) }) else {
        return false;
    };
    let Some(kind) = mobs::registered_kind(parent) else {
        return false;
    };
    let world = parent.get_entity().world.load_full();
    if parent.get_entity().entity_id == mate.get_entity().entity_id
        || !Arc::ptr_eq(&world, &mate.get_entity().world.load())
        || mobs::registered_kind(mate) != Some(kind)
        || !matches!(
            super::types().get(kind).and_then(|ai| ai.breeding),
            Some(Mode::Custom)
        )
        || !ready(parent)
        || !ready(mate)
    {
        return false;
    }
    let (Some(mob), Some(other)) = (parent.get_mob(), mate.get_mob()) else {
        return false;
    };
    let breeder = [mob, other]
        .into_iter()
        .filter_map(|m| m.get_mob_entity().breeder())
        .find_map(|id| world.get_player_by_uuid(id));
    // As in BreedGoal, cancellation still ends love mode for both parents.
    let approved = mob.approve_breeding(mate.get_entity().entity_id, -1, i32::from(xp));
    for adult in [parent, mate] {
        adult.reset_love();
        adult.set_breeding_cooldown(6000);
    }
    let Some(experience) = approved else {
        return false;
    };
    if let Some(player) = breeder {
        player.increment_stat(
            StatisticCategory::Custom,
            CustomStatistic::AnimalsBred as i32,
            1,
        );
        player.trigger_bred_animals(parent, mate, None);
    }
    if world.level_info.load().game_rules.mob_drops
        && let Ok(amount) = u32::try_from(experience)
        && amount > 0
    {
        ExperienceOrbEntity::spawn(&world, parent.get_entity().pos.load(), amount);
    }
    true
}
