//! Pay an actual pickup to one foreign side without lending its live capability.

use std::cell::Cell;

use moddedmc_api::abi::{self, EntityRef, Sink, Str, WorldRef};
use pumpkin_core::world::World;
use pumpkin_data::{BlockDirection, item_stack::ItemStack};
use pumpkin_nbt::{Nbt, compound::NbtCompound};

use super::super::{
    commit_item_edits,
    overflow::{contact, guards},
    shared_server,
};
use crate::{
    containers::{
        CONTENT_AUTOMATION, PlannedEntity, collect_plan, dispatch_content,
        ground_insert::with_ground,
    },
    content::{self, block_owner, world},
    menu_checkpoint::transfer::{
        Edit, ReplayError, Storage, Target,
        block::{
            ContentEntitySettlement, MixedDestination, decode_participant, with_fenced_content,
            with_fenced_destination,
        },
    },
    player_transactions::pickup_owner,
    stacks::read_exact_stack,
};

pub(super) unsafe extern "C" fn collect_provider(
    raw: WorldRef,
    entity: EntityRef,
    expected: Str,
    limit: u32,
    provider: *const abi::ItemCapacityWitness,
    local_guards: *const abi::ContentEntityEdit,
    local_count: usize,
    remote_guards: *const abi::ContentEntityEdit,
    remote_count: usize,
) -> u32 {
    if limit == 0
        || local_guards.is_null()
        || remote_guards.is_null()
        || local_count == 0
        || remote_count < 2
        || local_count.saturating_add(remote_count) >= abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS - 1
        || CONTENT_AUTOMATION.with(Cell::get)
    {
        return 0;
    }
    let Some(owner) = pickup_owner(raw, entity) else {
        return 0;
    };
    // SAFETY: the active pickup and caller lend the world, provider and bounded arrays.
    let (Some(source), Some(witness), local, remote) = (unsafe {
        (
            world(raw),
            provider.as_ref(),
            std::slice::from_raw_parts(local_guards, local_count),
            std::slice::from_raw_parts(remote_guards, remote_count),
        )
    }) else {
        return 0;
    };
    // SAFETY: this exact provider descriptor lends a world until return.
    let Some(destination) = (unsafe { world(witness.world) }) else {
        return 0;
    };
    if std::ptr::eq(source, destination) || shared_server(source, destination).is_none() {
        return 0;
    }
    let (Some(local), Some(remote), Some(attached)) = (
        guards(local),
        guards(remote),
        contact(witness.position, witness.face),
    ) else {
        return 0;
    };
    if !remote.iter().any(|cell| cell.position == attached)
        || local
            .iter()
            .chain(&remote)
            .any(|cell| block_owner(cell.expected.state.to_block()) != Some(owner))
    {
        return 0;
    }
    let (Some(receiver), Some(offered)) = (
        PickupReceiver::prepare(destination, witness, owner),
        exact_live_offer(entity, expected),
    ) else {
        return 0;
    };
    let Some((amount, after)) = receiver.plan(&offered, limit) else {
        return 0;
    };
    let route = Route {
        source,
        destination,
        local,
        remote,
    };
    route
        .commit(raw, entity, expected, &receiver, amount, after)
        .unwrap_or(0)
}

fn exact_live_offer(entity: EntityRef, expected: Str) -> Option<ItemStack> {
    let offered = read_exact_stack(expected)?;
    if offered.is_empty() || offered.item_count > offered.get_max_stack_size() {
        return None;
    }
    // SAFETY: the caller already matched this exact entity in the active callback.
    let item = unsafe { content::entity(entity) }?.get_item_entity()?;
    let actual = item.get_item_stack().try_lock().ok()?.to_nbt()?;
    // SAFETY: read_exact_stack checked the borrowed expected stack span above.
    (Nbt::from(actual).write_canonical() == unsafe { expected.bytes() }).then_some(offered)
}

struct PickupReceiver<'a> {
    witness: &'a abi::ItemCapacityWitness,
    cell: ContentEntitySettlement,
    face: BlockDirection,
    insert: abi::ContainerInsertPlanFn,
}

impl<'a> PickupReceiver<'a> {
    fn prepare(world: &World, witness: &'a abi::ItemCapacityWitness, owner: &str) -> Option<Self> {
        let cell = decode_participant(&abi::ContentEntityEdit {
            position: witness.position,
            state: witness.state,
            incarnation: witness.incarnation,
            expected: witness.expected,
            replacement: witness.expected,
        })?;
        let block = cell.expected.state.to_block();
        if block_owner(block).is_none_or(|provider| provider == owner) {
            return None;
        }
        // The same explicit opt-in as snapshot item plans. No live handler or generic pickup scope.
        content::item_snapshot_view(block)?;
        let insert = content::item_insert_plan(block)?;
        let (state, incarnation, nbt) = world.content_entity_snapshot(&cell.position)?;
        if state != cell.expected.state
            || incarnation != cell.expected.incarnation
            || cell.expected.entity.as_ref() != Some(&nbt)
        {
            return None;
        }
        Some(Self {
            witness,
            cell,
            face: BlockDirection::from_index(witness.face)?,
            insert,
        })
    }

    fn plan(&self, offered: &ItemStack, limit: u32) -> Option<(u32, NbtCompound)> {
        let unit = Nbt::from(offered.copy_with_count(1).to_nbt()?).write_canonical();
        let cap = limit.min(u32::from(offered.item_count));
        let mut before = self.cell.expected.entity.clone()?;
        let mut current = Nbt::from(before.clone()).write_canonical().to_vec();
        let mut moved = 0;
        for _ in 0..cap {
            let mut plan = PlannedEntity::default();
            let sink = Sink {
                ctx: (&raw mut plan).cast(),
                put: collect_plan,
            };
            // SAFETY: the provider receives only bounded NBT images and a synchronous sink.
            let accepted = dispatch_content(|| unsafe {
                (self.insert)(
                    self.witness.state,
                    self.face.to_index(),
                    Str::new(&current),
                    Str::new(&unit),
                    sink,
                )
            });
            if !accepted {
                break;
            }
            let next = plan.bytes.filter(|_| !plan.invalid)?;
            let after = content::read_nbt(&next)?;
            if after == before {
                break;
            }
            before = after;
            current = next;
            moved += 1;
        }
        (moved != 0).then_some((moved, before))
    }
}

struct Route<'a> {
    source: &'a World,
    destination: &'a World,
    local: Vec<ContentEntitySettlement>,
    remote: Vec<ContentEntitySettlement>,
}

impl Route<'_> {
    fn commit(
        mut self,
        raw: WorldRef,
        entity: EntityRef,
        expected: Str,
        receiver: &PickupReceiver<'_>,
        amount: u32,
        after: NbtCompound,
    ) -> Option<u32> {
        self.remote.push(ContentEntitySettlement {
            position: receiver.cell.position,
            expected: receiver.cell.expected.clone(),
            replacement: after.clone(),
        });
        with_ground(
            raw,
            entity,
            expected,
            amount,
            |mut ground, debit, offered| {
                let remote_gate = self.destination.try_entity_checkpoint()?;
                let local_gate = ground.gate;
                with_fenced_destination(
                    self.source,
                    local_gate,
                    &[],
                    MixedDestination::GuardedEntities(&self.local),
                    |_, _, _, _, _, _| {
                        with_fenced_content(
                            self.destination,
                            &remote_gate,
                            &[],
                            &self.remote,
                            |_, _, _, _, mut edits, target| {
                                // Re-plan the exact debited count while the unchanged route and the
                                // provider before-image are all pinned, then commit the two records.
                                if receiver.plan(offered, amount) != Some((amount, after)) {
                                    return false;
                                }
                                edits.push(debit);
                                commit_item_edits(
                                    self.source,
                                    edits,
                                    &mut CoupledPickup {
                                        ground: &mut ground,
                                        target,
                                    },
                                )
                            },
                        )
                    },
                )
                .is_some_and(|(committed, changes)| {
                    debug_assert!(changes.is_empty());
                    committed
                })
                .then_some(amount)
            },
        )
    }
}

struct CoupledPickup<'a> {
    ground: &'a mut dyn Storage,
    target: &'a mut dyn Storage,
}

impl CoupledPickup<'_> {
    fn store(&mut self, target: &Target) -> &mut dyn Storage {
        if matches!(target, Target::Entity(_)) {
            self.ground
        } else {
            self.target
        }
    }
}

impl Storage for CoupledPickup<'_> {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        self.store(target).read(target)
    }

    fn apply(&mut self, edit: &Edit) -> Result<(), ReplayError> {
        self.store(&edit.target).apply(edit)
    }
}
