//! A managed menu checkpoint with a registered living mob as its backing store.
use super::{PayloadKind, durable_actor_compare, parse_stack, payload_tag, same};
use crate::{content, mobs, saved_data::Transaction};
use moddedmc_api::abi::{self, EntityRef};
use pumpkin_core::entity::{Entity, living::LivingEntity};
use pumpkin_data::{data_component_impl::EquipmentSlot, item_stack::ItemStack};
use pumpkin_nbt::{compound::NbtCompound, tag::NbtTag};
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
    hand: Option<&'a HandEdit>,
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
            hand: None,
        }
    }

    pub(super) const fn with_hand(mut self, hand: Option<&'a HandEdit>) -> Self {
        self.hand = hand;
        self
    }

    /// Compare the native stack against the live mob and the flushed root.
    pub(super) fn update_hands(self, record: &mut NbtCompound) -> Option<()> {
        if let Some(edit) = self.hand {
            let current = self
                .living
                .entity_equipment
                .try_lock()
                .ok()?
                .get(&edit.slot);
            if !same(&current, &edit.expected) {
                return None;
            }
            edit.update_record(record)?;
        }
        Some(())
    }

    pub(super) fn publish_hands(self) {
        if let Some(edit) = self.hand {
            crate::equipment::apply_living_equipment(
                self.living,
                &edit.slot,
                edit.replacement.clone(),
                edit.suppress_drop,
            );
        }
    }

    pub(super) fn matches(self, entity: &Entity) -> bool {
        self.living.is_alive() && entity.pos.load() == self.position
    }
}

pub(super) struct HandEdit {
    slot: EquipmentSlot,
    expected: ItemStack,
    replacement: ItemStack,
    suppress_drop: bool,
}

impl HandEdit {
    pub(super) fn parse(edit: &abi::MobHandEquipmentEdit) -> Option<Self> {
        let slot = match edit.hand {
            0 => EquipmentSlot::MAIN_HAND,
            1 => EquipmentSlot::OFF_HAND,
            _ => return None,
        };
        let expected = parse_stack(edit.expected)?;
        let replacement = parse_stack(edit.replacement)?;
        if replacement.item_count > replacement.get_max_stack_size() {
            return None;
        }
        Some(Self {
            slot,
            expected,
            replacement,
            suppress_drop: edit.suppress_drop,
        })
    }

    pub(super) fn changes_stack(&self) -> bool {
        !same(&self.expected, &self.replacement)
    }

    fn update_record(&self, record: &mut NbtCompound) -> Option<()> {
        let name = self.slot.to_name();
        let mut equipment = record
            .get_compound("equipment")
            .cloned()
            .unwrap_or_default();
        if equipment.get_compound(name) != self.expected.to_nbt().as_ref()
            || (equipment.get(name).is_some() && equipment.get_compound(name).is_none())
        {
            return None;
        }
        if let Some(replacement) = self.replacement.to_nbt() {
            equipment.put_compound(name, replacement);
        } else {
            equipment.child_tags.remove(name);
        }
        if equipment.child_tags.is_empty() {
            record.child_tags.remove("equipment");
        } else {
            record.put_compound("equipment", equipment);
        }
        if self.suppress_drop {
            let mut chances = record
                .get_compound("drop_chances")
                .cloned()
                .unwrap_or_default();
            chances.put_float(name, 0.0);
            record.put_compound("drop_chances", chances);
        }
        Some(())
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
    let admission = Admission::new(kind, living, Vector3::new(x, y, z));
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

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use pumpkin_data::item::Item;

    #[test]
    fn equipment_checkpoint_preserves_the_other_hand_and_rejects_a_stale_stack() {
        let sword = ItemStack::new(1, &Item::IRON_SWORD);
        let shield = ItemStack::new(1, &Item::SHIELD);
        let replacement = ItemStack::new(1, &Item::DIAMOND_SWORD);
        let mut worn = sword.clone();
        worn.set_damage(7);
        let name = EquipmentSlot::MAIN_HAND.to_name();
        let offhand = EquipmentSlot::OFF_HAND.to_name();
        let mut equipment = NbtCompound::new();
        equipment.put_compound(name, worn.to_nbt().unwrap());
        equipment.put_compound(offhand, shield.to_nbt().unwrap());
        let mut record = NbtCompound::new();
        record.put_compound("equipment", equipment);
        let mut chances = NbtCompound::new();
        chances.put_float(offhand, 1.0);
        record.put_compound("drop_chances", chances);

        let mut edit = HandEdit {
            slot: EquipmentSlot::MAIN_HAND,
            expected: sword,
            replacement: replacement.clone(),
            suppress_drop: true,
        };
        let before = record.clone();
        assert!(edit.update_record(&mut record).is_none());
        assert_eq!(record, before);

        edit.expected = worn;
        edit.update_record(&mut record).unwrap();
        let equipment = record.get_compound("equipment").unwrap();
        assert_eq!(equipment.get_compound(name), replacement.to_nbt().as_ref());
        assert_eq!(equipment.get_compound(offhand), shield.to_nbt().as_ref());
        let chances = record.get_compound("drop_chances").unwrap();
        assert_eq!(chances.get_float(name), Some(0.0));
        assert_eq!(chances.get_float(offhand), Some(1.0));

        let after = record.clone();
        assert!(edit.update_record(&mut record).is_none());
        assert_eq!(record, after);
        edit.expected = replacement;
        edit.replacement = ItemStack::EMPTY.clone();
        edit.update_record(&mut record).unwrap();
        let equipment = record.get_compound("equipment").unwrap();
        assert!(equipment.get(name).is_none());
        assert_eq!(equipment.get_compound(offhand), shield.to_nbt().as_ref());
    }
}
