use std::sync::PoisonError;

use moddedmc_api::abi::{EntityRef, Pos, villager_poi_kind};
use pumpkin_core::entity::{
    EntityBase, ai::brain::memory::types, mob::Mob, passive::villager::VillagerEntity,
};
use pumpkin_data::environment_attribute::Activity;

use crate::content::entity;

fn native_villager(base: &dyn EntityBase) -> Option<&VillagerEntity> {
    if !base.get_entity().is_alive() || super::registered_kind(base).is_some() {
        return None;
    }
    base.cast_any().downcast_ref()
}

pub(super) unsafe extern "C" fn villager_poi(raw: EntityRef, kind: u8, out: *mut Pos) -> bool {
    let memory = match kind {
        villager_poi_kind::HOME => types::HOME,
        villager_poi_kind::JOB_SITE => types::JOB_SITE,
        villager_poi_kind::MEETING_POINT => types::MEETING_POINT,
        _ => return false,
    };
    // SAFETY: the host provides the borrowed entity and the SDK passes a writable output.
    let (Some(villager), Some(out)) = (unsafe { entity(raw) }.and_then(native_villager), unsafe {
        out.as_mut()
    }) else {
        return false;
    };
    let world = villager.get_entity().world.load();
    let position = villager
        .get_mob_entity()
        .with_brain(villager, |brain| brain.get(memory).copied());
    let Some(position) = position.filter(|position| position.dimension.id == world.dimension.id)
    else {
        return false;
    };
    let pos = position.pos.0;
    *out = Pos {
        x: pos.x,
        y: pos.y,
        z: pos.z,
    };
    true
}

pub(super) unsafe extern "C" fn set_villager_alarm(raw: EntityRef, alarm: bool) -> bool {
    // SAFETY: the host provides the borrowed entity for this call.
    let Some(villager) = (unsafe { entity(raw) }).and_then(native_villager) else {
        return false;
    };
    let world = villager.get_entity().world.load();
    let time = world
        .level_time
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .world_age;
    villager.get_mob_entity().with_brain(villager, |brain| {
        if alarm {
            brain.set_active_activity_if_possible(Activity::Hide);
            brain.set(types::IS_PANICKING, true);
            brain.set(types::HEARD_BELL_TIME, time);
        } else {
            brain.set_active_activity_if_possible(Activity::Meet);
            brain.erase(types::IS_PANICKING.id());
            brain.erase(types::HEARD_BELL_TIME.id());
            brain.erase(types::HIDING_PLACE.id());
        }
    });
    true
}
