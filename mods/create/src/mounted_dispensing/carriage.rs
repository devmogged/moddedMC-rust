//! One ordinary carriage visit. A native slot or item drop and the train's
//! paid cargo must share one decision. Never emit first and save the train later.
use super::*;
use moddedmc_api::{block_output::ArchiveEdit, containers, saved_data, stacks};

#[derive(Clone, Copy)]
pub(crate) struct Visit {
    actor: usize,
    block: usize,
    dropper: bool,
    outlet: Outlet,
}

pub(crate) enum Effect {
    Internal,
    Insert {
        target: Pos,
        face: u8,
        slot: u32,
        expected: Vec<u8>,
        offered: Vec<u8>,
    },
    Spawn {
        position: [f64; 3],
        velocity: [f64; 3],
        offered: Vec<u8>,
    },
}

impl Visit {
    pub(crate) fn collect(body: &Blocks, before: Frame, after: Frame) -> Vec<Self> {
        body.dispensing_actors
            .iter()
            .enumerate()
            .filter_map(|(actor, movement)| {
                let (block, dropper, outlet) = movement.arrival(body, before, after)?;
                Some(Self {
                    actor,
                    block,
                    dropper,
                    outlet,
                })
            })
            .collect()
    }

    /// Work only on the decoded archive image. A refused commit discards this
    /// image without touching the live train, actual receiver or native fluid.
    pub(crate) fn prepare(self, world: World<'_>, body: &mut Blocks) -> Option<(Effect, bool)> {
        let actor = body.dispensing_actors.get_mut(self.actor)?;
        if actor.index as usize != self.block {
            return None;
        }
        let mut changed = std::mem::replace(&mut actor.first_movement, false);
        let fallback = |changed: bool| changed.then_some((Effect::Internal, false));
        let Some((slot, raw, action)) =
            select_stack(world, body, self.block, self.dropper, &mut changed)
        else {
            return fallback(changed);
        };
        let paid = stack_without_slot(&raw, 1);
        let effect = match action {
            Action::Ordinary => {
                let Some(effect) = self.delivery(world, &paid) else {
                    return fallback(changed);
                };
                effect
            }
            Action::Bottle => {
                let Some(potion) = water_potion(world, self.outlet) else {
                    return fallback(changed);
                };
                if keep_container(body, self.block, &potion)? {
                    Effect::Internal
                } else {
                    self.spawn(world, &potion)?
                }
            }
            // No published native fluid-cell + opaque train archive operation.
            // Neither a source nor a paid bucket may move independently.
            Action::EmptyBucket | Action::FilledBucket(_) => return fallback(changed),
        };
        debit(body, self.block, slot, &raw)?;
        Some((effect, true))
    }

    fn spawn(self, world: World<'_>, item: &Value) -> Option<Effect> {
        let Outlet {
            origin,
            normal,
            motion,
        } = self.outlet;
        let (position, velocity) = ejection(world, origin, normal, motion);
        Some(Effect::Spawn {
            position,
            velocity,
            offered: fastnbt::to_bytes(item).ok()?,
        })
    }

    fn delivery(self, world: World<'_>, item: &Value) -> Option<Effect> {
        let target = self.outlet.target();
        let state = world.block_state(target)?;
        let containers = CONTAINERS.get()?;
        let face = closest_face(self.outlet.normal) as u8 ^ 1;
        let journal = containers::require_ticking_archive_slot_transfer()
            .or_else(|_| containers::require_archive_slot_transfer())
            .ok()?;
        if !journal.checkpointable_at(world, target, face, 0) {
            // An ordinary hopper lookup may unpack a sealed native chest or
            // decorated pot. Inspect the untouched BE before looking up any handler.
            if world.block_entity(target).is_some()
                || containers.at(world, target, NO_FACE).is_some()
            {
                return None;
            }
            return self.spawn(world, item);
        }
        if !other_half_admitted(journal, world, target, face, state) {
            return None;
        }
        let receiver = containers.at(world, target, face)?;
        let count = receiver.slots()?;
        let offered = fastnbt::to_bytes(item).ok()?;
        // The release stacks into occupied matching slots before empty ones.
        for occupied in [true, false] {
            for slot in 0..count {
                let expected = receiver.stack(slot).unwrap_or_default();
                if expected.is_empty() == occupied
                    || !receiver
                        .insert(slot, &offered, true)
                        .is_some_and(|r| r.is_empty())
                {
                    continue;
                }
                if !journal.checkpointable(&receiver, slot) {
                    return None;
                }
                return Some(Effect::Insert {
                    target,
                    face,
                    slot,
                    expected,
                    offered,
                });
            }
        }
        None
    }

    pub(crate) fn cue(self, world: World<'_>) {
        dispense_cue(world, self.outlet.origin, self.outlet.normal);
    }
}

fn other_half_admitted(
    journal: containers::ArchiveSlotTransfer,
    world: World<'_>,
    target: Pos,
    face: u8,
    state: u32,
) -> bool {
    let Some(description) = CONTENT.get().and_then(|api| api.describe_state(state)) else {
        return false;
    };
    !((description.starts_with("minecraft:chest[")
        || description.starts_with("minecraft:trapped_chest["))
        && (description.contains("type=left") || description.contains("type=right")))
        || journal.checkpointable_at(world, target, face, 27)
}

impl Effect {
    pub(crate) fn commit(self, world: World<'_>, edit: ArchiveEdit<'_>) -> bool {
        match self {
            Self::Internal => saved_data::require_checked().is_ok_and(|s| s.write(world, edit)),
            Self::Insert {
                target,
                face,
                slot,
                expected,
                offered,
            } => containers::require_ticking_archive_slot_transfer()
                .or_else(|_| containers::require_archive_slot_transfer())
                .is_ok_and(|journal| {
                    world.block_state(target).is_some_and(|state| {
                        journal.checkpointable_at(world, target, face, 0)
                            && other_half_admitted(journal, world, target, face, state)
                    }) && journal.insert_at(world, (target, face, slot), &expected, &offered, edit)
                }),
            Self::Spawn {
                position,
                velocity,
                offered,
            } => edit.expected.is_some_and(|before| {
                stacks::require_archive_spawn().is_ok_and(|j| {
                    saved_data::flush_funded(world, edit.key, before)
                        && j.spawn(
                            world,
                            position,
                            velocity,
                            &offered,
                            edit.key,
                            before,
                            edit.replacement,
                        )
                })
            }),
        }
    }
}
