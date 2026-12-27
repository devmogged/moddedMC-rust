//! One ordinary carriage visit. A native slot or item drop and the train's
//! paid cargo must share one decision. Never emit first and save the train later.
use super::*;
use moddedmc_api::fluid_world::{ArchiveBucketAction, ArchiveBucketOverflow};
use moddedmc_api::{
    block_output::ArchiveEdit, containers, projectile_world::MountedDispenseSite, saved_data,
    stacks,
};

#[derive(Clone, Copy)]
pub(crate) struct Visit {
    actor: usize,
    block: usize,
    dropper: bool,
    outlet: Outlet,
}

pub(crate) enum Effect {
    Internal,
    Bucket {
        target: (Pos, u32),
        action: PaidBucketAction,
        overflow: Option<ArchiveBucketOverflow>,
    },
    Insert {
        target: Pos,
        face: u8,
        slot: u32,
        expected: Vec<u8>,
        offered: Vec<u8>,
    },
    Spawn(SpawnPlan),
    Firework {
        activation: Pos,
        normal: [f64; 3],
        offered: Vec<u8>,
    },
    MountedNative {
        native: NativeOutput,
        site: MountedDispenseSite,
        offered: Vec<u8>,
    },
    Hive {
        target: (Pos, u32),
        overflow: Option<SpawnPlan>,
    },
}

pub(crate) struct SpawnPlan {
    position: [f64; 3],
    velocity: [f64; 3],
    offered: Vec<u8>,
}

pub(crate) enum PaidBucketAction {
    Ordinary(ArchiveBucketAction),
    Registered { fluid: String, place: bool },
}

impl PaidBucketAction {
    fn source(&self) -> (&str, bool) {
        match self {
            Self::Ordinary(ArchiveBucketAction::EmptyWater) => ("minecraft:water", true),
            Self::Ordinary(ArchiveBucketAction::EmptyLava) => ("minecraft:lava", true),
            Self::Ordinary(ArchiveBucketAction::FillWater) => ("minecraft:water", false),
            Self::Ordinary(ArchiveBucketAction::FillLava) => ("minecraft:lava", false),
            Self::Registered { fluid, place } => (fluid, *place),
        }
    }
}

#[derive(Clone, Copy)]
enum OpenOutlet {
    Loose,
    Rocket,
    Native(NativeOutput),
}

#[derive(Clone, Copy)]
pub(crate) enum NativeOutput {
    Payload,
    SpawnEgg,
}

enum BucketPlacement {
    Place(Effect),
    Blocked,
}

/// The released explicit bucket and bottle handlers both inherit the
/// default native Container check before their fluid/hive action executes.
/// Only the known ordinary rail-side Barrel is admitted in this slice.
fn explicit_barrel_container(action: &Action, state: &str) -> bool {
    matches!(action, Action::EmptyBucket | Action::Bottle)
        && state.split('[').next() == Some("minecraft:barrel")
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
            select_stack(world, body, self.block, self.dropper, true, &mut changed)
        else {
            return fallback(changed);
        };
        let paid = stack_without_slot(&raw, 1);
        if world
            .block_state(self.outlet.target())
            .and_then(|state| CONTENT.get()?.describe_state(state))
            .is_some_and(|state| explicit_barrel_container(&action, &state))
        {
            // The native receiver must admit the exact selected item before
            // the staged carriage row is debited. A full, sealed, missing,
            // wrong-face or stale Barrel cannot fall through to a loose item,
            // a fluid mutation, or a bottle return on this chosen route.
            let Some(effect @ Effect::Insert { .. }) =
                self.delivery(world, &paid, OpenOutlet::Loose)
            else {
                return fallback(changed);
            };
            debit(body, self.block, slot, &raw)?;
            // A successful container insertion has no open-outlet cue.
            return Some((effect, false));
        }
        let outlet = match action {
            Action::Firework => OpenOutlet::Rocket,
            Action::NativeDispense => OpenOutlet::Native(NativeOutput::Payload),
            Action::SpawnEgg => OpenOutlet::Native(NativeOutput::SpawnEgg),
            _ => OpenOutlet::Loose,
        };
        let effect = match action {
            Action::Ordinary | Action::Firework | Action::NativeDispense | Action::SpawnEgg => {
                let Some(effect) = self.delivery(world, &paid, outlet) else {
                    return fallback(changed);
                };
                effect
            }
            Action::Bottle => {
                let hive = full_hive(world, self.outlet);
                let result = if hive.is_some() {
                    plain_stack("minecraft:honey_bottle")
                } else if let Some(potion) = water_potion(world, self.outlet) {
                    potion
                } else {
                    return fallback(changed);
                };
                let overflow = if keep_container(body, self.block, &result)? {
                    None
                } else {
                    Some(self.spawn(world, &result)?)
                };
                match (hive, overflow) {
                    (Some(target), overflow) => Effect::Hive { target, overflow },
                    (None, Some(spawn)) => Effect::Spawn(spawn),
                    (None, None) => Effect::Internal,
                }
            }
            Action::EmptyBucket => {
                let Some(effect) = self.pickup(world, body, &paid) else {
                    return fallback(changed);
                };
                effect
            }
            Action::FilledBucket(ref fluid) => {
                // A custom stack-size component may have refilled this slot
                // from mounted storage after selection. The wrapped result
                // replaces ONE whole stack: discard this speculative image
                // rather than consuming several paid buckets for one source.
                if count(&raw) != 1 {
                    return None;
                }
                let Some(placement) = self.place(world, fluid) else {
                    return fallback(changed);
                };
                let BucketPlacement::Place(effect) = placement else {
                    // Wrapped vanilla bucket placement ejects the still-filled
                    // stack on a known solid refusal. This is NOT the empty
                    // bucket from the successful path, nor an insertion into it.
                    let effect = Effect::Spawn(self.spawn(world, &paid)?);
                    debit(body, self.block, slot, &raw)?;
                    return Some((effect, true));
                };
                // Vanilla's wrapped placement returns the empty directly to
                // the selected slot. It isn't a separate extra container.
                let selected = private_items_mut(body, self.block)?
                    .iter_mut()
                    .find(|item| super::slot(item) == Some(slot))?;
                *selected = with_slot(plain_stack("minecraft:bucket"), slot);
                return Some((effect, true));
            }
        };
        debit(body, self.block, slot, &raw)?;
        // The released default returns immediately when a native Container
        // handles the item, regardless of which open-outlet action it preempts.
        let cue = matches!(outlet, OpenOutlet::Loose) && !matches!(effect, Effect::Insert { .. });
        Some((effect, cue))
    }

    fn place(self, world: World<'_>, fluid: &str) -> Option<BucketPlacement> {
        let action = match fluid {
            "minecraft:water" => PaidBucketAction::Ordinary(ArchiveBucketAction::EmptyWater),
            "minecraft:lava" => PaidBucketAction::Ordinary(ArchiveBucketAction::EmptyLava),
            fluid => PaidBucketAction::Registered {
                fluid: fluid.to_owned(),
                place: true,
            },
        };
        let water = matches!(
            action,
            PaidBucketAction::Ordinary(ArchiveBucketAction::EmptyWater)
        );
        let target = self.outlet.target();
        let cell = fluid_world::require().ok()?.inspect(world, target)?;
        let vacant = CONTENT.get()?.state("minecraft:air") == Some(cell.state);
        if !(vacant || (water && cell.has_waterlogged_property && !cell.waterlogged)) {
            // Unavailable, replaceable and already-wet cells are still handled
            // conservatively; no policy treats an unknown target as a refusal.
            return (!cell.replaceable && cell.blocks_motion && cell.fluid.is_none())
                .then_some(BucketPlacement::Blocked);
        }
        Some(BucketPlacement::Place(Effect::Bucket {
            target: (target, cell.state),
            action,
            overflow: None,
        }))
    }

    fn pickup(self, world: World<'_>, body: &mut Blocks, empty: &Value) -> Option<Effect> {
        let target = self.outlet.target();
        let cell = fluid_world::require().ok()?.inspect(world, target)?;
        if !(cell.source && (cell.liquid_block || cell.waterlogged)) {
            if cell.liquid_block {
                // Create's explicit BucketPickup branch shrinks after even an
                // empty pickup result. Keep the flowing cell unchanged.
                return Some(Effect::Internal);
            }
            return self.spawn(world, empty).map(Effect::Spawn);
        }
        let fluid = cell.fluid.as_deref()?;
        let (action, filled) = match fluid {
            "minecraft:water" => (
                PaidBucketAction::Ordinary(ArchiveBucketAction::FillWater),
                "minecraft:water_bucket".to_owned(),
            ),
            "minecraft:lava" => (
                PaidBucketAction::Ordinary(ArchiveBucketAction::FillLava),
                "minecraft:lava_bucket".to_owned(),
            ),
            fluid => {
                let binding = fluid_world::require_registration().ok()?.by_fluid(fluid)?;
                (
                    PaidBucketAction::Registered {
                        fluid: binding.source,
                        place: false,
                    },
                    binding.bucket,
                )
            }
        };
        // Offer the filled result while the paid empty still occupies its
        // selected slot. A full body emits that same one filled return.
        let overflow = if keep_container(body, self.block, &plain_stack(&filled))? {
            None
        } else {
            Some(ejection(
                world,
                self.outlet.origin,
                self.outlet.normal,
                self.outlet.motion,
            ))
        };
        Some(Effect::Bucket {
            target: (target, cell.state),
            action,
            overflow,
        })
    }

    fn spawn(self, world: World<'_>, item: &Value) -> Option<SpawnPlan> {
        let Outlet {
            origin,
            normal,
            motion,
        } = self.outlet;
        let (position, velocity) = ejection(world, origin, normal, motion);
        Some(SpawnPlan {
            position,
            velocity,
            offered: fastnbt::to_bytes(item).ok()?,
        })
    }

    fn delivery(self, world: World<'_>, item: &Value, outlet: OpenOutlet) -> Option<Effect> {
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
            return match outlet {
                OpenOutlet::Rocket => Some(Effect::Firework {
                    activation: self.outlet.origin,
                    normal: self.outlet.normal,
                    offered: fastnbt::to_bytes(item).ok()?,
                }),
                OpenOutlet::Native(native) => Some(Effect::MountedNative {
                    native,
                    site: MountedDispenseSite {
                        activation: self.outlet.origin,
                        normal: self.outlet.normal,
                        carrier_motion: self.outlet.motion,
                    },
                    offered: fastnbt::to_bytes(item).ok()?,
                }),
                OpenOutlet::Loose => self.spawn(world, item).map(Effect::Spawn),
            };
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
            Self::Bucket {
                target,
                action,
                overflow,
            } => edit.expected.is_some_and(|before| {
                if !saved_data::flush_funded(world, edit.key, before) {
                    return false;
                }
                if let (PaidBucketAction::Ordinary(kind), None) = (&action, overflow) {
                    return fluid_world::require_archive_bucket()
                        .is_ok_and(|journal| journal.compare(world, target, *kind, edit));
                }
                let (source, place) = action.source();
                fluid_world::require_registered_archive_bucket().is_ok_and(|journal| {
                    journal.compare_source(world, target, source, place, overflow, edit)
                })
            }),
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
            Self::Spawn(spawn) => spawn.commit(world, edit),
            Self::Firework {
                activation,
                normal,
                offered,
            } => {
                let committed = edit.expected.is_some_and(|before| {
                    moddedmc_api::projectile_world::require_machine_fireworks().is_ok_and(|api| {
                        saved_data::flush_funded(world, edit.key, before)
                            && api.mounted(world, activation, normal, &offered, edit)
                    })
                });
                if committed {
                    sound(world, activation, "minecraft:entity.firework_rocket.shoot");
                    dispense_particles(world, activation, normal);
                }
                committed
            }
            Self::MountedNative {
                native,
                site,
                offered,
            } => edit.expected.is_some_and(|before| {
                if !saved_data::flush_funded(world, edit.key, before) {
                    return false;
                }
                match native {
                    NativeOutput::Payload => {
                        moddedmc_api::projectile_world::require_mounted_native_dispensing()
                            .is_ok_and(|api| api.dispense(world, site, &offered, edit))
                    }
                    NativeOutput::SpawnEgg => {
                        moddedmc_api::projectile_world::require_mounted_spawn_eggs()
                            .is_ok_and(|api| api.spawn(world, site, &offered, edit))
                    }
                }
            }),
            Self::Hive {
                target: (position, expected),
                overflow,
            } => world.bottle_full_beehive(position, expected, || match overflow {
                Some(spawn) => spawn.commit(world, edit),
                None => saved_data::require_checked().is_ok_and(|s| s.write(world, edit)),
            }),
        }
    }
}

impl SpawnPlan {
    fn commit(self, world: World<'_>, edit: ArchiveEdit<'_>) -> bool {
        edit.expected.is_some_and(|before| {
            stacks::require_archive_spawn().is_ok_and(|j| {
                saved_data::flush_funded(world, edit.key, before)
                    && j.spawn(
                        world,
                        self.position,
                        self.velocity,
                        &self.offered,
                        edit.key,
                        before,
                        edit.replacement,
                    )
            })
        })
    }
}

#[cfg(test)]
mod explicit_container_tests {
    use super::*;

    #[test]
    fn explicit_barrel_priority_only_selects_the_two_reviewed_actions() {
        let barrel = "minecraft:barrel[facing=up,open=false]";
        assert!(explicit_barrel_container(&Action::EmptyBucket, barrel));
        assert!(explicit_barrel_container(&Action::Bottle, barrel));
        assert!(!explicit_barrel_container(&Action::Bottle, "minecraft:beehive[honey_level=5]"));
        assert!(!explicit_barrel_container(&Action::EmptyBucket, "minecraft:water[level=0]"));
        assert!(!explicit_barrel_container(&Action::EmptyBucket, "minecraft:chest[facing=east,type=single]"));
        assert!(!explicit_barrel_container(&Action::FilledBucket("minecraft:water".into()), barrel));
        assert!(!explicit_barrel_container(&Action::Ordinary, barrel));
    }
}
