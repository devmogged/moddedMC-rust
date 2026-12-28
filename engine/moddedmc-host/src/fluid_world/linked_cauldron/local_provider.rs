//! A local typed provider pays with a far linked owned bank, not a second tick.

use moddedmc_api::abi::{self, WorldRef};
use pumpkin_core::world::World;

use super::{
    ContentEntitySettlement, Edit, ReplayError, Storage, Target, adjacent_machine, block_owner,
    commit, decode_participant, linked_world_server, owns_block_in_tick, unchanged,
    with_fenced_content, world,
};
use crate::{
    content,
    fluid_world::live_provider::{self, ProviderGroup},
};

pub(super) unsafe extern "C" fn compare(
    local: WorldRef,
    provider: *const abi::FluidProviderEdit,
    local_guards: *const abi::ContentEntityEdit,
    local_count: usize,
    remote: WorldRef,
    remote_cells: *const abi::ContentEntityEdit,
    remote_count: usize,
) -> bool {
    let consumer_count = local_count.saturating_add(remote_count);
    if local_guards.is_null()
        || remote_cells.is_null()
        || local_count < 2
        || remote_count < 3
        || consumer_count >= abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS
    {
        return false;
    }
    // SAFETY: the worlds, descriptor and bounded witness arrays are lent synchronously.
    let (Some(here), Some(far), Some(provider), local_guards, remote_cells) = (unsafe {
        (
            world(local),
            world(remote),
            provider.as_ref(),
            std::slice::from_raw_parts(local_guards, local_count),
            std::slice::from_raw_parts(remote_cells, remote_count),
        )
    }) else {
        return false;
    };
    if std::ptr::eq(here, far) || linked_world_server(here, far).is_none() {
        return false;
    }
    let (Some(local_guards), Some(remote_cells)) =
        (decode_cells(local_guards), decode_cells(remote_cells))
    else {
        return false;
    };
    let Some(machine) = adjacent_machine(provider.position, provider.face) else {
        return false;
    };
    let Some(device) = local_guards.iter().find(|cell| cell.position == machine) else {
        return false;
    };
    let Some(owner) = block_owner(device.expected.state.to_block()) else {
        return false;
    };
    let Some(provider_owner) = here
        .get_block_state_id_if_loaded(&content::block_pos(provider.position))
        .and_then(|state| block_owner(state.to_block()))
    else {
        return false;
    };
    if provider_owner == owner
        || !owns_block_in_tick(local, device.expected.state)
        || !local_guards.iter().all(unchanged)
        || !remote_cells.iter().any(|cell| !unchanged(cell))
        || remote_cells.iter().filter(|cell| unchanged(cell)).count() < 2
        || local_guards
            .iter()
            .chain(&remote_cells)
            .any(|cell| block_owner(cell.expected.state.to_block()) != Some(owner))
    {
        return false;
    }
    content::without_tick_owner(|| {
        live_provider::settle_linked(local, here, provider, consumer_count, |group| {
            group.owner != owner && settle(here, far, local_guards, &remote_cells, group)
        })
    })
}

fn decode_cells(raw: &[abi::ContentEntityEdit]) -> Option<Vec<ContentEntitySettlement>> {
    raw.iter().map(decode_participant).collect()
}

fn settle(
    here: &World,
    far: &World,
    mut local_guards: Vec<ContentEntitySettlement>,
    remote_cells: &[ContentEntitySettlement],
    mut group: ProviderGroup,
) -> bool {
    if group.archive.is_some() {
        return false;
    }
    let (Some(local_gate), Some(remote_gate)) =
        (here.try_entity_checkpoint(), far.try_entity_checkpoint())
    else {
        return false;
    };
    group.cells.append(&mut local_guards);
    with_fenced_content(
        here,
        &local_gate,
        &[],
        &group.cells,
        |_, local_dimension, _, _, mut edits, local| {
            with_fenced_content(
                far,
                &remote_gate,
                &[],
                remote_cells,
                |_, remote_dimension, _, _, remote_edits, remote| {
                    edits.extend(remote_edits);
                    commit(
                        here,
                        edits,
                        &mut CoupledCells {
                            local_dimension,
                            remote_dimension,
                            local,
                            remote,
                        },
                    )
                },
            )
        },
    )
}

struct CoupledCells<'a> {
    local_dimension: &'a str,
    remote_dimension: &'a str,
    local: &'a mut dyn Storage,
    remote: &'a mut dyn Storage,
}

impl CoupledCells<'_> {
    fn for_target(&mut self, target: &Target) -> Result<&mut dyn Storage, ReplayError> {
        match target {
            Target::Cell { dimension, .. } if dimension == self.local_dimension => Ok(self.local),
            Target::Cell { dimension, .. } if dimension == self.remote_dimension => Ok(self.remote),
            _ => Err(ReplayError::Stale),
        }
    }
}

impl Storage for CoupledCells<'_> {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        self.for_target(target)?.read(target)
    }

    fn apply(&mut self, edit: &Edit) -> Result<(), ReplayError> {
        self.for_target(&edit.target)?.apply(edit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Store(Option<Vec<u8>>);

    impl Storage for Store {
        fn read(&mut self, _: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
            Ok(self.0.clone())
        }

        fn apply(&mut self, edit: &Edit) -> Result<(), ReplayError> {
            self.0.clone_from(&edit.after);
            Ok(())
        }
    }

    #[test]
    fn equal_positions_use_their_own_dimension() {
        let mut local = Store::default();
        let mut remote = Store::default();
        let mut coupled = CoupledCells {
            local_dimension: "minecraft:the_nether",
            remote_dimension: "minecraft:overworld",
            local: &mut local,
            remote: &mut remote,
        };
        let target = |dimension: &str| Target::Cell {
            dimension: dimension.to_owned(),
            pos: [3, 64, 3],
        };
        let nether = target("minecraft:the_nether");
        let overworld = target("minecraft:overworld");
        for (target, value) in [(&nether, 1), (&overworld, 2)] {
            assert!(
                coupled
                    .apply(&Edit {
                        target: target.clone(),
                        before: None,
                        after: Some(vec![value]),
                    })
                    .is_ok()
            );
        }
        assert_eq!(coupled.read(&nether).ok(), Some(Some(vec![1])));
        assert_eq!(coupled.read(&overworld).ok(), Some(Some(vec![2])));
        assert!(coupled.read(&target("minecraft:the_end")).is_err());
    }
}
