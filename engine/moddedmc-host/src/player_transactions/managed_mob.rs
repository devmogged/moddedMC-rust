//! A managed menu checkpoint with a registered living mob as its backing store.
use super::{PayloadKind, durable_actor_compare, payload_tag};
use crate::{content, mobs, saved_data::Transaction};
use moddedmc_api::abi::{self, EntityRef};
use pumpkin_core::entity::{Entity, living::LivingEntity};
use pumpkin_util::math::vector3::Vector3;
use std::ffi::c_void;

pub static TABLE: abi::ManagedMobTransactionsV1 = abi::ManagedMobTransactionsV1 {
    size: size_of::<abi::ManagedMobTransactionsV1>(),
    commit,
};

#[derive(Clone, Copy)]
pub(super) struct Admission<'a> {
    pub kind: &'static str,
    living: &'a LivingEntity,
    position: Vector3<f64>,
}

impl<'a> Admission<'a> {
    pub(super) const fn new(
        kind: &'static str,
        living: &'a LivingEntity,
        position: Vector3<f64>,
    ) -> Self {
        Self {
            kind,
            living,
            position,
        }
    }

    pub(super) fn matches(self, entity: &Entity) -> bool {
        self.living.is_alive() && entity.pos.load() == self.position
    }
}

unsafe extern "C" fn commit(
    transaction: *mut c_void,
    mob: EntityRef,
    edit: *const abi::ManagedMobStateEdit,
) -> bool {
    // SAFETY: the transaction, mob and edit belong to the live callback.
    let (Some(transaction), Some(mob), Some(edit)) = (
        unsafe { transaction.cast::<Transaction>().as_mut() },
        unsafe { content::entity(mob) },
        unsafe { edit.as_ref() },
    ) else {
        return false;
    };
    let (Some(kind), Some(living), Some(before), Some(after)) = (
        mobs::registered_kind(mob),
        mob.get_living_entity(),
        payload_tag(edit.expected),
        payload_tag(edit.replacement),
    ) else {
        return false;
    };
    let actor = mob.get_entity();
    if mob.get_player().is_some()
        || actor.entity_uuid.as_bytes() != &edit.uuid
        || edit.uuid == [0; 16]
        || before == after
    {
        return false;
    }
    let [x, y, z] = edit.position.0;
    let admission = Admission {
        kind,
        living,
        position: Vector3::new(x, y, z),
    };
    transaction.persist_journaled_external(|world, owner, checkpoint| {
        if kind
            .split_once(':')
            .is_none_or(|(namespace, _)| namespace != owner)
        {
            return false;
        }
        // SAFETY: the transaction borrows the managed menu's world until return.
        let Some(world) = (unsafe { content::world(world) }) else {
            return false;
        };
        durable_actor_compare(
            world,
            actor,
            PayloadKind::ManagedMob(admission),
            None,
            &[],
            Some((before, after)),
            Vec::new(),
            None,
            Some(checkpoint),
            None,
            Vec::new(),
        )
        .is_some()
    })
}
