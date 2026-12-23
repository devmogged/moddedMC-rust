//! Cable transfers always plan against the inventory's own dimension.
use super::{CheckpointSlot, Endpoint, Live, SlotCheckpoint, Stack, cradle, registered};
use moddedmc_api::{
    containers::LinkedItemEnd::{self, Content, Native},
    content::{UNLOADED_STATE, World},
    multi_entity_cas::{self, Participant},
};

impl Live<'_> {
    pub(crate) fn native<'a>(
        &self,
        endpoint: Endpoint,
        slot: u32,
        expected: &'a [u8],
    ) -> Option<LinkedItemEnd<'a>> {
        let mut state = [UNLOADED_STATE];
        if !self.world.read(&[endpoint.target], &mut state) || state[0] == UNLOADED_STATE {
            return None;
        }
        Some(Native {
            position: endpoint.target,
            state: state[0],
            slot,
            face: endpoint.face,
            expected,
        })
    }

    /// A cable or Cradle owns its complete replacement. The native side is
    /// checked by the host. Never split one move into extraction and refund.
    pub(crate) fn commit(
        &self,
        debit: LinkedItemEnd<'_>,
        destination: World<'_>,
        credit: LinkedItemEnd<'_>,
        moved: &[u8],
    ) -> bool {
        if self.world.dimension_id() != destination.dimension_id() {
            return self
                .machines
                .compare(self.world, debit, destination, credit, moved);
        }
        let insert = matches!(debit, Content(_));
        match (debit, credit) {
            (Content(from), Content(to)) => {
                multi_entity_cas::require().is_ok_and(|cas| cas.compare(self.world, &[from, to]))
            }
            (
                Native {
                    position,
                    face,
                    slot,
                    state,
                    expected,
                },
                Content(cell),
            )
            | (
                Content(cell),
                Native {
                    position,
                    face,
                    slot,
                    state,
                    expected,
                },
            ) => self.mixed.compare_at(
                self.world,
                position,
                face,
                slot,
                state,
                expected,
                moved,
                insert,
                &[cell],
            ),
            // Same-world native transfers use the host's ordinary move operation.
            (Native { .. }, Native { .. }) => false,
        }
    }

    fn accepted(&self, target: Endpoint, slot: u32, item: &Stack, count: u32) -> Option<u32> {
        let left = self.insert_slot(target, slot, &item.with_count(count)?, true)?;
        if left.is_empty() {
            return Some(count);
        }
        let remaining = Stack::parse(&left)?;
        (remaining.same_item(item) && remaining.count < count).then(|| count - remaining.count)
    }

    /// Quote a local registered provider in its actual cable tick. Beyond a
    /// Receiver only explicit pure snapshot plans can debit/credit a Link;
    /// do not wake its live handler or pretend to own the other world's tick.
    /// Commit both physical after-images together, never debit and refund.
    pub(crate) fn transfer_registered(
        &self,
        (source, slot): (Endpoint, u32),
        item: &Stack,
        destination: &Live<'_>,
        (target, target_slot): (Endpoint, u32),
        count: u32,
    ) -> Option<u32> {
        use crate::topology::Role;
        let source_before = self.registered_snapshot(source);
        let target_before = destination.registered_snapshot(target);
        let linked = self.world.dimension_id() != destination.world.dimension_id();
        let source_plan = |count: u32| {
            let before = source_before.clone()?;
            if linked && source.role != Role::Import {
                let count = u8::try_from(count.min(99)).ok()?;
                registered::take_snapshot_slot(self.world, source, slot, item, before, count)
            } else {
                registered::take_slot(self, source, slot, item, before, count)
            }
        };
        let planned_source = if source_before.is_some() {
            Some(source_plan(count)?)
        } else {
            None
        };
        let offered = planned_source
            .as_ref()
            .map_or(count, |(_, paid)| paid.count);
        let mut credit = None;
        let amount = if let Some(before) = target_before {
            let (edit, accepted) = if linked && target.role != Role::Export {
                registered::put_snapshot(destination.world, target, before, item, offered)
            } else {
                registered::put(
                    &destination.container(target)?,
                    target.target,
                    before,
                    item,
                    offered,
                )
            }?;
            credit = Some(edit);
            accepted
        } else {
            // No registered side should reach this path without its loaded,
            // observed incarnation. Do not fall back to another inventory.
            source_before.as_ref()?;
            destination.accepted(target, target_slot, item, offered)?
        };
        let debit = match planned_source {
            Some((quote, paid)) if paid.count == amount => Some(quote),
            Some(_) => Some(
                source_plan(amount)
                    .filter(|(_, paid)| paid.count == amount)?
                    .0,
            ),
            None => None,
        };
        let from = match &debit {
            Some(edit) => Content(edit.at()),
            None => self.native(source, slot, &item.raw)?,
        };
        let native_before;
        let to = match &credit {
            Some(edit) => Content(edit.at()),
            None => {
                native_before = destination.stack(target, target_slot).unwrap_or_default();
                destination.native(target, target_slot, &native_before)?
            }
        };
        self.commit(from, destination.world, to, &item.with_count(amount)?)
            .then_some(amount)
    }

    pub(crate) fn transfer(
        &self,
        (source, slot): (Endpoint, u32),
        item: &Stack,
        destination: &Live<'_>,
        (target, target_slot): (Endpoint, u32),
        count: u32,
    ) -> Option<u32> {
        let count = count.min(item.count);
        if !source.is_cradle()
            && !target.is_cradle()
            && self.world.dimension_id() == destination.world.dimension_id()
        {
            return Some(self.transfers.transfer(
                self.world,
                (source.target, source.face, slot),
                &item.raw,
                (target.target, target.face, target_slot),
                count,
            ));
        }
        if target.is_cradle() {
            if source.is_cradle() || target_slot != 0 {
                return None;
            }
            let edit = cradle::plan(destination.world, target.target, item, count, true)?;
            let committed = self.commit(
                self.native(source, slot, &item.raw)?,
                destination.world,
                Content(edit.participant()),
                &item.with_count(edit.moved)?,
            );
            return edit
                .settle(destination.world, committed)
                .then_some(edit.moved);
        }
        let before = destination.stack(target, target_slot).unwrap_or_default();
        let credit = destination.native(target, target_slot, &before)?;
        let accepted = destination.accepted(target, target_slot, item, count)?;
        if source.is_cradle() {
            let edit = cradle::plan(self.world, source.target, item, accepted, false)?;
            let committed = self.commit(
                Content(edit.participant()),
                destination.world,
                credit,
                &item.with_count(edit.moved)?,
            );
            return edit.settle(self.world, committed).then_some(edit.moved);
        }
        self.commit(
            self.native(source, slot, &item.raw)?,
            destination.world,
            credit,
            &item.with_count(accepted)?,
        )
        .then_some(accepted)
    }

    /// Settle an inventory edit with a processing cable in its own world.
    /// The caller may be operating on storage reached through a Receiver.
    pub fn checkpoint_slot(&self, cable_world: World<'_>, checkpoint: SlotCheckpoint<'_>) -> bool {
        let SlotCheckpoint {
            cable,
            expected_filter,
            replacement_filter,
            endpoint,
            slot,
            moved,
            insert,
        } = checkpoint;
        let Some(snapshot) = cable_world.entity_snapshot(cable) else {
            return false;
        };
        let Some(replacement) = crate::filter::transaction_replacement(
            &snapshot,
            "storagenetwork:process_kabel",
            expected_filter,
            replacement_filter,
        ) else {
            return false;
        };
        let cable = Content(Participant {
            position: cable,
            expected: &snapshot,
            replacement: &replacement,
        });
        let commit = |storage| {
            if insert {
                self.in_world(cable_world)
                    .commit(cable, self.world, storage, moved)
            } else {
                self.commit(storage, cable_world, cable, moved)
            }
        };
        let (slot, expected) = match slot {
            CheckpointSlot::Exact { index, expected } => (index, expected),
            CheckpointSlot::Registered(edit) => {
                // A local plan may borrow its provider's actual sided callback.
                return edit.position == endpoint.target
                    && cable_world.dimension_id() == self.world.dimension_id()
                    && commit(Content(edit));
            }
            CheckpointSlot::LinkedRegistered(edit) => {
                // A foreign pure quote is valid only for this exact linked
                // inventory, and is paid together with the cable's escrow cell.
                return edit.position == endpoint.target
                    && endpoint.role == crate::topology::Role::Link
                    && cable_world.dimension_id() != self.world.dimension_id()
                    && commit(Content(edit));
            }
        };
        if endpoint.is_cradle() {
            let Some(item) = Stack::parse(moved) else {
                return false;
            };
            if insert && slot != 0
                || !insert
                    && !Stack::parse(expected)
                        .is_some_and(|stack| stack.same_item(&item) && stack.count >= item.count)
            {
                return false;
            }
            let Some(edit) = cradle::plan(self.world, endpoint.target, &item, item.count, insert)
            else {
                return false;
            };
            return edit.moved == item.count
                && edit.settle(self.world, commit(Content(edit.participant())));
        }
        self.native(endpoint, slot, expected).is_some_and(commit)
    }
}
