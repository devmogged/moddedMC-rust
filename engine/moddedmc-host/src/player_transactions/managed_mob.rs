//! A managed menu checkpoint with a registered living mob as its backing store.
use super::{PayloadKind, actor_block_edit, durable_actor_compare, parse_stack, payload_tag, same};
use crate::{content, mobs, saved_data::Transaction};
use moddedmc_api::abi::{self, EntityRef, Str, WorldRef};
use pumpkin_core::entity::{Entity, EntityBase, living::LivingEntity, mob::MobEntity};
use pumpkin_data::{data_component_impl::EquipmentSlot, item_stack::ItemStack};
use pumpkin_nbt::compound::NbtCompound;
use pumpkin_util::math::vector3::Vector3;
use std::ffi::c_void;

pub static TABLE: abi::ManagedMobTransactionsV2 = abi::ManagedMobTransactionsV2 {
    base: abi::ManagedMobTransactionsV1 {
        size: size_of::<abi::ManagedMobTransactionsV2>(),
        commit,
    },
    pick_up_one,
    settle_cell,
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
            equipment.child_tags.remove(name.as_ref());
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

unsafe extern "C" fn pick_up_one(
    raw: WorldRef,
    mob: EntityRef,
    loose: EntityRef,
    expected: Str,
) -> bool {
    // SAFETY: all three handles are borrowed from the current owner tick.
    let (Some(world), Some(mob), Some(item), Some(expected)) = (unsafe {
        (
            content::world(raw),
            content::entity(mob),
            content::entity(loose).and_then(EntityBase::get_item_entity),
            crate::stacks::read_exact_stack(expected),
        )
    }) else {
        return false;
    };
    let ground = item.get_entity();
    let actor = mob.get_entity();
    let Some(living) = mob.get_living_entity() else {
        return false;
    };
    if mobs::registered_kind(mob).is_none()
        || !std::ptr::eq(world, actor.world.load().as_ref())
        || !std::ptr::eq(world, ground.world.load().as_ref())
        || actor.pos.load().squared_distance_to_vec(&ground.pos.load()) >= 3.0
    {
        return false;
    }
    // The native pickup checks removal and plugin refusal before this closure, and sends
    // pickup/count metadata after it. The actual gear and donor change in the same stage.
    living
        .pick_up_from(item, 1, |live| {
            let _mutation = actor.try_checkpoint_mutation()?;
            if !same(live, &expected)
                || !living.is_alive()
                || !std::ptr::eq(world, actor.world.load().as_ref())
                || !std::ptr::eq(world, ground.world.load().as_ref())
                || actor.pos.load().squared_distance_to_vec(&ground.pos.load()) >= 3.0
            {
                return None;
            }
            let slot = EquipmentSlot::OFF_HAND;
            let mut gear = living.entity_equipment.try_lock().ok()?;
            if !gear.get(&slot).is_empty() {
                return None;
            }
            let picked = live.split(1);
            gear.put(&slot, picked.clone());
            drop(gear);
            let mut chances = living
                .equipment_drop_chances
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            chances.insert(slot.clone(), MobEntity::GUARANTEED_DROP_CHANCE);
            drop(chances);
            living.send_equipment_changes(&[(slot, picked)]);
            Some(())
        })
        .flatten()
        .is_some()
}

unsafe extern "C" fn settle_cell(
    raw: WorldRef,
    mob: EntityRef,
    expected: Str,
    replacement: Str,
    cell: *const abi::ContentEntityEdit,
) -> bool {
    // SAFETY: the loaded world, mob and checked cell are borrowed for this call.
    let (Some(world), Some(mob), Some(cell)) = (
        unsafe { content::world(raw) },
        unsafe { content::entity(mob) },
        unsafe { cell.as_ref() },
    ) else {
        return false;
    };
    let (Some(kind), Some(living), Some(block)) = (
        mobs::registered_kind(mob),
        mob.get_living_entity(),
        actor_block_edit(cell),
    ) else {
        return false;
    };
    let actor = mob.get_entity();
    let position = actor.pos.load();
    let abi::Pos { x, y, z } = cell.position;
    if kind.split_once(':').map(|(owner, _)| owner)
        != block
            .before
            .state
            .to_block()
            .name
            .split_once(':')
            .map(|(owner, _)| owner)
        || position.squared_distance_to(f64::from(x) + 0.5, f64::from(y) + 0.5, f64::from(z) + 0.5)
            > 6.25
        || expected.len == 0
        || crate::saved_data::external_checkpoint().is_some()
    {
        return false;
    }
    let Some(hand) = HandEdit::parse(&abi::MobHandEquipmentEdit {
        hand: 1,
        expected,
        replacement,
        suppress_drop: false,
    }) else {
        return false;
    };
    let guard = Admission::new(kind, living, position).with_hand(Some(&hand));
    durable_actor_compare(
        world,
        actor,
        PayloadKind::ManagedMob(guard),
        None,
        &[],
        None,
        Vec::new(),
        None,
        None,
        Some(block),
        Vec::new(),
    )
    .is_some()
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
