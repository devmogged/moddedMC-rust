//! A managed menu checkpoint with a registered living mob as its backing store.
use super::{
    DataEdit, PayloadKind, actor_block_edit, actor_matches, actor_return_publication,
    durable_actor_compare, parse_data, parse_stack, payload_tag, same,
};
use crate::{content, mobs, saved_data::Transaction};
use moddedmc_api::abi::{self, EntityRef, Str, WorldRef};
use pumpkin_core::entity::{Entity, EntityBase, living::LivingEntity, mob::MobEntity};
use pumpkin_data::{data_component_impl::EquipmentSlot, item_stack::ItemStack};
use pumpkin_nbt::compound::NbtCompound;
use pumpkin_util::math::vector3::Vector3;
use std::ffi::c_void;

pub static TABLE: abi::ManagedMobTransactionsV3 = abi::ManagedMobTransactionsV3 {
    base: abi::ManagedMobTransactionsV2 {
        base: abi::ManagedMobTransactionsV1 {
            size: size_of::<abi::ManagedMobTransactionsV3>(),
            commit,
        },
        pick_up_one,
        settle_cell,
    },
    mature_item,
    pick_up_mature_one,
    release_hands,
};

#[derive(Clone, Copy)]
pub(super) struct Admission<'a> {
    pub kind: &'static str,
    living: &'a LivingEntity,
    position: Vector3<f64>,
    hands: [Option<&'a HandEdit>; 2],
    checked_empty_release: bool,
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
            hands: [None, None],
            checked_empty_release: false,
        }
    }

    pub(super) const fn with_hand(mut self, hand: Option<&'a HandEdit>) -> Self {
        self.hands[0] = hand;
        self
    }

    const fn with_release(
        mut self,
        hands: [Option<&'a HandEdit>; 2],
        checked_empty_release: bool,
    ) -> Self {
        self.hands = hands;
        self.checked_empty_release = checked_empty_release;
        self
    }

    pub(super) const fn checked_empty_release(self) -> bool {
        self.checked_empty_release
    }

    /// Compare every selected native hand against the live mob and the flushed root.
    pub(super) fn update_hands(self, record: &mut NbtCompound) -> Option<()> {
        if self.hands.iter().any(Option::is_some) {
            let gear = self.living.entity_equipment.try_lock().ok()?;
            for edit in self.hands.into_iter().flatten() {
                if !edit.matches_live(&gear.get(&edit.slot)) {
                    return None;
                }
            }
            drop(gear);
            update_hand_records(record, self.hands)?;
        }
        Some(())
    }

    pub(super) fn publish_hands(self) {
        for edit in self.hands.into_iter().flatten() {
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

fn update_hand_records(record: &mut NbtCompound, hands: [Option<&HandEdit>; 2]) -> Option<()> {
    if let [Some(first), Some(second)] = hands {
        // Do not even replace the staged root with one edited hand if the other
        // persisted preimage disagrees. Legacy one-hand callers need no extra clone.
        let mut next = record.clone();
        first.update_record(&mut next)?;
        second.update_record(&mut next)?;
        *record = next;
    } else {
        for hand in hands.into_iter().flatten() {
            hand.update_record(record)?;
        }
    }
    Some(())
}

pub(super) struct HandEdit {
    slot: EquipmentSlot,
    expected: ItemStack,
    replacement: ItemStack,
    suppress_drop: bool,
    release: bool,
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
            release: false,
        })
    }

    fn release(slot: EquipmentSlot, raw: Str) -> Option<Self> {
        let expected = if raw.len == 0 {
            ItemStack::EMPTY.clone()
        } else {
            crate::stacks::read_exact_stack(raw)?
        };
        if expected.item_count > expected.get_max_stack_size() {
            return None;
        }
        Some(Self {
            slot,
            expected,
            replacement: ItemStack::EMPTY.clone(),
            suppress_drop: false,
            release: true,
        })
    }

    fn matches_live(&self, current: &ItemStack) -> bool {
        if self.release {
            current.to_nbt() == self.expected.to_nbt()
                && (current.is_empty() || current.uid == self.expected.uid)
        } else {
            same(current, &self.expected)
        }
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

fn serial_owner(raw: WorldRef, mob: &dyn EntityBase) -> Option<&'static str> {
    let owner = mobs::receiver_owner(mob)?;
    (mobs::selector_kind(mob.get_entity()).is_some()
        && content::in_named_owner_tick(raw, owner))
    .then_some(owner)
}

fn owned_data(owner: &str, data: &abi::ActorDataEdit) -> Option<DataEdit> {
    let mut edit = parse_data(std::slice::from_ref(data))?;
    let edit = edit.pop()?;
    (edit.key.split_once(':')?.0 == owner).then_some(edit)
}

unsafe extern "C" fn mature_item(raw: WorldRef, loose: EntityRef) -> bool {
    // SAFETY: the world and actual item are borrowed for this observation.
    let (Some(world), Some(item)) = (unsafe {
        (
            content::world(raw),
            content::entity(loose).and_then(EntityBase::get_item_entity),
        )
    }) else {
        return false;
    };
    let ground = item.get_entity();
    let Some(_guard) = ground.try_checkpoint_mutation() else {
        return false;
    };
    !ground.is_removed()
        && std::ptr::eq(world, ground.world.load().as_ref())
        // The release checks Entity.tickCount, not persisted ItemEntity Age.
        && ground.tick_count_including_sleep() > 5
}

unsafe extern "C" fn pick_up_one(
    raw: WorldRef,
    mob: EntityRef,
    loose: EntityRef,
    expected: Str,
) -> bool {
    // SAFETY: legacy callers borrow exact handles as before.
    unsafe { pick_up(raw, mob, loose, expected, None) }
}

unsafe extern "C" fn pick_up_mature_one(
    raw: WorldRef,
    mob: EntityRef,
    loose: EntityRef,
    expected: Str,
    state: *const abi::ActorDataEdit,
) -> bool {
    // SAFETY: the complete state descriptor, actor and item are borrowed for this call.
    let Some(state) = (unsafe { state.as_ref() }) else {
        return false;
    };
    // SAFETY: the same handle lifetimes continue into the native acceptance.
    unsafe { pick_up(raw, mob, loose, expected, Some(state)) }
}

unsafe fn pick_up(
    raw: WorldRef,
    mob: EntityRef,
    loose: EntityRef,
    expected: Str,
    state: Option<&abi::ActorDataEdit>,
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
    let Some(kind) = mobs::registered_kind(mob) else {
        return false;
    };
    let witness = if let Some(state) = state {
        let Some(edit) = serial_owner(raw, mob).and_then(|owner| owned_data(owner, state)) else {
            return false;
        };
        if edit.expected.is_none() || edit.expected != edit.replacement {
            return false;
        }
        {
            let Some(_guard) = ground.try_checkpoint_mutation() else {
                return false;
            };
            if ground.is_removed()
                || !std::ptr::eq(world, ground.world.load().as_ref())
                || ground.tick_count_including_sleep() <= 5
            {
                return false;
            }
        }
        Some(edit)
    } else {
        None
    };
    if !std::ptr::eq(world, actor.world.load().as_ref())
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
            // Never wait on the ground gate while the native pickup owns the stack lock.
            // Recheck the released session tick count and world after the native event.
            let _ground_guard = if let Some(edit) = witness.as_ref() {
                let guard = ground.try_checkpoint_mutation()?;
                if serial_owner(raw, mob).is_none()
                    || ground.is_removed()
                    || !std::ptr::eq(world, ground.world.load().as_ref())
                    || ground.tick_count_including_sleep() <= 5
                {
                    return None;
                }
                let saved = actor.custom_data().try_lock().ok()?;
                let admission = Admission::new(kind, living, actor.pos.load());
                if !actor_matches(
                        &saved,
                        PayloadKind::ManagedMob(admission),
                        None,
                        std::slice::from_ref(edit),
                    )
                {
                    return None;
                }
                Some(guard)
            } else {
                None
            };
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

unsafe extern "C" fn release_hands(
    raw: WorldRef,
    mob: EntityRef,
    edit: *const abi::ManagedMobHandsRelease,
) -> bool {
    // SAFETY: the real current handles and all exact descriptors are borrowed.
    let (Some(world), Some(mob), Some(edit)) = (unsafe {
        (content::world(raw), content::entity(mob), edit.as_ref())
    }) else {
        return false;
    };
    let (Some(kind), Some(living), Some(owner)) = (
        mobs::registered_kind(mob),
        mob.get_living_entity(),
        serial_owner(raw, mob),
    ) else {
        return false;
    };
    let actor = mob.get_entity();
    let [x, y, z] = edit.position.0;
    let position = Vector3::new(x, y, z);
    if mob.get_player().is_some()
        || !living.is_alive()
        || actor.entity_uuid.as_bytes() != &edit.uuid
        || edit.uuid == [0; 16]
        || !(1..=3).contains(&edit.selected)
        || !std::ptr::eq(world, actor.world.load().as_ref())
        || actor.pos.load() != position
        || crate::saved_data::external_checkpoint().is_some()
    {
        return false;
    }
    let before = [
        (EquipmentSlot::MAIN_HAND, edit.main),
        (EquipmentSlot::OFF_HAND, edit.off),
    ];
    let mut hands = [None, None];
    for (index, (slot, stack)) in before.into_iter().enumerate() {
        if edit.selected & (1 << index) == 0 {
            if stack.len != 0 {
                return false;
            }
            continue;
        }
        let Some(hand) = HandEdit::release(slot, stack) else {
            return false;
        };
        hands[index] = Some(hand);
    }
    // Derive every publication from an actual native hand, not caller bytes.
    // The durable checkpoint rechecks these same native UIDs and saved images.
    let Ok(gear) = living.entity_equipment.try_lock() else {
        return false;
    };
    for hand in hands.iter_mut().flatten() {
        let live = gear.get(&hand.slot);
        if live.to_nbt() != hand.expected.to_nbt() {
            return false;
        }
        hand.expected = live;
    }
    drop(gear);
    let mut publications = Vec::new();
    for hand in hands.iter().flatten().filter(|hand| !hand.expected.is_empty()) {
        let Some(output) = actor_return_publication(
            world,
            abi::Vec3([x, y, z]),
            hand.expected.clone(),
        ) else {
            return false;
        };
        publications.push(output);
    }
    // SAFETY: an optional complete owner descriptor is borrowed from this call.
    let data = unsafe { edit.data.as_ref() };
    let data = if let Some(data) = data {
        let Some(data) = owned_data(owner, data) else {
            return false;
        };
        vec![data]
    } else {
        Vec::new()
    };
    let checked_empty = publications.is_empty()
        && data.len() == 1
        && data[0].expected.is_some()
        && data[0].expected == data[0].replacement;
    // No unguarded empty transaction; a checked empty retry instead proves the real
    // selected hands and an existing exact owner-state preimage at the normal checkpoint.
    if publications.is_empty() && !checked_empty && data.iter().all(|e| e.expected == e.replacement) {
        return false;
    }
    let admission = Admission::new(kind, living, position)
        .with_release([hands[0].as_ref(), hands[1].as_ref()], checked_empty);
    durable_actor_compare(
        world,
        actor,
        PayloadKind::ManagedMob(admission),
        None,
        &[],
        None,
        data,
        None,
        None,
        None,
        publications,
    )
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

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_data::item::Item;
    use pumpkin_nbt::Nbt;

    fn release(slot: EquipmentSlot, stack: &ItemStack) -> Result<HandEdit, &'static str> {
        let bytes = stack
            .to_nbt()
            .map(|nbt| Nbt::from(nbt).write_canonical())
            .unwrap_or_default();
        HandEdit::release(slot, Str::new(&bytes)).ok_or("valid saved release image")
    }

    #[test]
    fn two_native_hand_images_must_both_match_before_record_changes() -> Result<(), &'static str> {
        let main = ItemStack::new(2, &Item::PAPER);
        let off = ItemStack::new(1, &Item::DIAMOND);
        let mut equipment = NbtCompound::new();
        equipment.put_compound(
            EquipmentSlot::MAIN_HAND.to_name(),
            main.to_nbt().ok_or("main stack")?,
        );
        equipment.put_compound(
            EquipmentSlot::OFF_HAND.to_name(),
            off.to_nbt().ok_or("offhand stack")?,
        );
        let mut record = NbtCompound::new();
        record.put_compound("equipment", equipment);
        let before = record.clone();
        let mut first = release(EquipmentSlot::MAIN_HAND, &main)?;
        first.expected = main.clone();
        assert!(first.matches_live(&main));
        assert!(!first.matches_live(&ItemStack::new(2, &Item::PAPER)));
        let wrong = release(EquipmentSlot::OFF_HAND, &ItemStack::new(1, &Item::EMERALD))?;
        assert!(update_hand_records(&mut record, [Some(&first), Some(&wrong)]).is_none());
        assert_eq!(record, before);
        let second = release(EquipmentSlot::OFF_HAND, &off)?;
        assert!(update_hand_records(&mut record, [Some(&first), Some(&second)]).is_some());
        assert!(record.get("equipment").is_none());
        let empty = release(EquipmentSlot::MAIN_HAND, ItemStack::EMPTY)?;
        assert!(update_hand_records(&mut record, [Some(&empty), None]).is_some());
        assert!(HandEdit::release(EquipmentSlot::OFF_HAND, Str::new(b"bad")).is_none());
        Ok(())
    }
}
