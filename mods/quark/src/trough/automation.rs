//! Shared hopper and inventory changes. Publish a new view only after settlement.
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    containers::{self, MixedItemTransfer},
    content::{EntitySnapshot, World},
    item_input::{self, HopperEntityOutput, HopperTransfer, Offer, Take},
    multi_entity_cas::Participant,
    stacks,
};

use super::{ACCESS, MENU, Trough, read, refresh};
use crate::change_count;

static MIXED: std::sync::OnceLock<MixedItemTransfer> = std::sync::OnceLock::new();

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    let input = item_input::require()?;
    input.require_output()?;
    input.require_hopper_transfer()?;
    let _ = MIXED.set(containers::require_ticking_mixed_item_transfer()?);
    Ok(())
}

impl Trough {
    fn insert(&mut self, item: &[u8]) -> Option<()> {
        let api = stacks::require().ok()?;
        if api.info(item)?.count != 1 {
            return None;
        }
        for (index, slot) in self.slots.iter().enumerate() {
            let Some(stack) = slot else {
                self.slots[index] = Some(item.to_vec());
                return Some(());
            };
            let info = api.info(stack)?;
            if info.count < info.max_count && self.contains(index, item) {
                self.slots[index] = Some(change_count(stack, 1)?);
                return Some(());
            }
        }
        None
    }

    fn remove(&mut self, slot: u32, expected: &[u8]) -> Option<Vec<u8>> {
        let i = usize::try_from(slot).ok()?;
        self.contains(i, expected).then_some(())?;
        self.consume(i)
    }

    fn publish(
        &self,
        world: World<'_>,
        pos: Pos,
        before: &EntitySnapshot,
        persist: impl FnOnce() -> bool,
    ) -> bool {
        let Some(&(menus, kind)) = MENU.get() else {
            return false;
        };
        if !menus.mutate(
            world,
            kind,
            before.incarnation,
            &ACCESS,
            &self.slots,
            persist,
        ) {
            return false;
        }
        refresh(world, pos, before, self);
        true
    }

    pub(super) fn save(&self, world: World<'_>, pos: Pos, before: &EntitySnapshot) -> bool {
        let Some(bytes) = self.bytes() else {
            return false;
        };
        self.publish(world, pos, before, || {
            world.compare_entity(pos, before, &bytes)
        })
    }
}

pub(crate) fn receive(offer: Offer<'_>) -> u32 {
    let Some((before, mut trough)) = read(offer.world, offer.position) else {
        return 0;
    };
    u32::from(
        before.state == offer.state
            && trough.insert(offer.stack).is_some()
            && (offer.simulate || trough.save(offer.world, offer.position, &before)),
    )
}

pub(crate) fn take(take: Take<'_>) -> Option<Vec<u8>> {
    let (before, mut trough) = read(take.world, take.position)?;
    if before.state != take.state {
        return None;
    }
    let slot = usize::try_from(take.slot).ok()?;
    if let Some(expected) = take.expected {
        let item = trough.remove(take.slot, expected)?;
        return trough
            .save(take.world, take.position, &before)
            .then_some(item);
    }
    trough.consume(slot)
}

pub(crate) fn transfer_hopper(transfer: HopperTransfer<'_>) -> bool {
    let Some((before, mut trough)) = read(transfer.world, transfer.position) else {
        return false;
    };
    if before.state != transfer.state {
        return false;
    }
    let planned = if let Some(slot) = transfer.output_slot {
        trough.remove(slot, transfer.item).is_some()
    } else {
        trough.insert(transfer.item).is_some()
    };
    if !planned {
        return false;
    }
    let (Some(mixed), Some(replacement)) = (MIXED.get(), trough.bytes()) else {
        return false;
    };
    trough.publish(transfer.world, transfer.position, &before, || {
        mixed.compare_at(
            transfer.world,
            transfer.hopper,
            containers::NO_FACE,
            transfer.hopper_slot,
            transfer.hopper_state,
            transfer.expected,
            transfer.item,
            transfer.output_slot.is_some(),
            &[Participant {
                position: transfer.position,
                expected: &before,
                replacement: &replacement,
            }],
        )
    })
}

pub(crate) fn plan_entity_output(output: HopperEntityOutput<'_>) -> Option<Vec<u8>> {
    if output.committed {
        if let Some((before, trough)) = read(output.world, output.position)
            && before.incarnation == output.incarnation
        {
            trough.publish(output.world, output.position, &before, || {
                output
                    .world
                    .entity_snapshot(output.position)
                    .is_some_and(|now| {
                        now.incarnation == before.incarnation && now.nbt == before.nbt
                    })
            });
        }
        return None;
    }
    let mut trough = Trough::read(output.saved)?;
    trough.remove(output.slot, output.item)?;
    trough.bytes()
}
