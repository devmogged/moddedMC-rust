//! Native entity callbacks are shared by every module in one mod.
use std::sync::OnceLock;

use moddedmc_api::{
    RegistrationError, Registry,
    native_entity::{ActorKind, Actors, Event},
};

static KIND: OnceLock<ActorKind> = OnceLock::new();

pub(crate) fn kind(reg: &mut Registry<'_>, actors: Actors) -> Result<ActorKind, RegistrationError> {
    if let Some(kind) = KIND.get() {
        return Ok(*kind);
    }
    let kind = actors.register(reg, event)?;
    KIND.set(kind).map_err(|_| RegistrationError::DuplicateId)?;
    Ok(kind)
}

fn event(event: Event<'_>) -> bool {
    let Some(data) = event.actor.data() else {
        return false;
    };
    // Existing Totems of Holding carry only their 16-byte archive ID.
    if data.as_slice() == event.actor.uuid {
        crate::oddities::totem::actor_event(event)
    } else if data.starts_with(crate::parrot_eggs::PREFIX) {
        crate::parrot_eggs::event(event, &data)
    } else {
        crate::mob_catalogue::soul_bead::event(event, &data)
    }
}

pub(crate) fn fresh_id() -> [u8; 16] {
    let mut id: [u8; 16] = rand::random();
    id[6] = (id[6] & 0x0f) | 0x40;
    id[8] = (id[8] & 0x3f) | 0x80;
    id
}
