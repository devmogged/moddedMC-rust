//! Plan an exact movement at an External Storage slot. The caller publishes
//! its own block entity edit and this movement together, or neither.
use crate::{
    Runtime, Stack,
    mixed_export::native_stack,
    transfer::{self, Endpoint, External},
};
use moddedmc_api::{
    Pos,
    containers::{self, Container},
    content::{EntitySnapshot, UNLOADED_STATE, World},
    multi_entity_cas::Participant,
};

pub(super) struct ExternalSlots<'w> {
    container: Container<'w>,
    world: World<'w>,
    position: Pos,
    state: u32,
    pub size: u32,
}

pub(super) enum Change<'w> {
    Entity {
        site: Pos,
        before: EntitySnapshot,
        replacement: Vec<u8>,
    },
    Slot {
        container: Container<'w>,
        slot: u32,
        state: u32,
        expected: Vec<u8>,
        raw: Vec<u8>,
        insert: bool,
    },
}

impl Change<'_> {
    pub fn commit(self, api: Runtime, world: World<'_>, other: Participant<'_>) -> bool {
        match self {
            Self::Entity {
                site,
                before,
                replacement,
            } => api.multi_entity_cas.compare(
                world,
                &[
                    other,
                    Participant {
                        position: site,
                        expected: &before,
                        replacement: &replacement,
                    },
                ],
            ),
            Self::Slot {
                container,
                slot,
                state,
                expected,
                raw,
                insert,
            } => api
                .mixed_item
                .compare(&container, slot, state, &expected, &raw, insert, &[other]),
        }
    }
}

impl<'w> ExternalSlots<'w> {
    pub fn open(api: Runtime, world: World<'w>, endpoint: Endpoint) -> Option<Self> {
        let mut state = [UNLOADED_STATE];
        if !world.read(&[endpoint.pos], &mut state) || state[0] == UNLOADED_STATE {
            return None;
        }
        let container = api.containers.at(world, endpoint.pos, endpoint.face)?;
        let size = container.slots().filter(|n| *n <= 256)?;
        Some(Self {
            container,
            world,
            position: endpoint.pos,
            state: state[0],
            size,
        })
    }

    pub fn plan(
        &self,
        slot: u32,
        policy: &External,
        want: &Stack,
        remaining: u32,
        insert: bool,
        fuzzy: bool,
    ) -> Option<(Stack, u32, Change<'w>)> {
        let provider = self.world.entity_snapshot(self.position);
        let expected = self.container.stack(slot).unwrap_or_default();
        let (item, moved) = if insert {
            if !policy.can_insert || !policy.allows(want) {
                return None;
            }
            let rest = self
                .container
                .insert(slot, &native_stack(want, remaining)?, true)?;
            let left = if rest.is_empty() {
                0
            } else {
                Stack::parse(&rest).filter(|s| s.same_item(want))?.count
            };
            (want.clone(), remaining.checked_sub(left)?)
        } else {
            let sample = Stack::parse(&expected)?;
            if !policy.can_extract
                || !transfer::matches_filter(want, &sample, fuzzy)
                || !policy.allows(&sample)
            {
                return None;
            }
            let item = self
                .container
                .extract(slot, remaining, true)
                .and_then(|raw| Stack::parse(&raw))?;
            if !item.same_item(&sample) || item.count > remaining {
                return None;
            }
            let count = item.count;
            (item, count)
        };
        if moved == 0 {
            return None;
        }
        let raw = native_stack(&item, moved)?;
        // A modded inventory owns its slot layout. Its pure plan supplies the
        // replacement image, never fall back to a live transfer.
        let edit = if let Some(before) = provider {
            let plans = containers::require_item_plans().ok()?;
            let replacement = if insert {
                plans.insert(&self.container, &before, &raw)?
            } else {
                let change =
                    plans.extract(&self.container, &before, slot, u8::try_from(moved).ok()?)?;
                let taken = Stack::parse(&change.stack)?;
                if !taken.same_item(&item) || taken.count != moved {
                    return None;
                }
                change.entity
            };
            Change::Entity {
                site: self.position,
                before,
                replacement,
            }
        } else {
            Change::Slot {
                container: self.container,
                slot,
                state: self.state,
                expected,
                raw,
                insert,
            }
        };
        Some((item, moved, edit))
    }
}
