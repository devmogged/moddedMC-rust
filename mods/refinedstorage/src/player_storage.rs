//! Exact transfers between network storage and a player.
use crate::{
    Runtime,
    network::Network,
    stack::Stack,
    storage_policy,
    transfer::{self, Endpoint, Provider},
    wireless_energy::Charge,
};
use moddedmc_api::{
    Player, Pos,
    containers::{NativeSlotCredit, NativeSlotDebit},
    content::{EntitySnapshot, UNLOADED_STATE, World},
    entities::Entity,
    interaction::UseBlock,
    player_transactions::{BlockEntityEdit, SlotEdit},
};

pub(crate) struct Edit {
    pub(crate) slot: u32,
    pub(crate) before: Vec<u8>,
    pub(crate) after: Vec<u8>,
}

/// Debit the exact selected stack together with its destination entity.
/// Block-use receives a detached stack copy; leave it unchanged so the
/// vanilla use handler does not write that copy back over the host CAS.
pub(crate) fn debit_held(
    api: Runtime,
    ctx: &UseBlock<'_>,
    item: &Stack,
    amount: u32,
    site: Pos,
    snapshot: &EntitySnapshot,
    replacement: &[u8],
) -> bool {
    HeldDebit::new(ctx, item)
        .is_some_and(|mut held| held.commit(api, site, snapshot, replacement, amount))
}

/// A sequence of independently atomic transfers from the same physical slot.
/// After each successful transaction, the exact replacement becomes the next
/// preimage. A selection change or rejected CAS stops the remaining transfers.
pub(crate) struct HeldDebit<'a> {
    player: Entity<'a>,
    world: World<'a>,
    slot: u32,
    before: Vec<u8>,
    item: Stack,
    remaining: u32,
    creative: bool,
    require_selected: bool,
    charge: Option<Charge>,
}

impl<'a> HeldDebit<'a> {
    pub(crate) fn new(ctx: &UseBlock<'a>, item: &Stack) -> Option<Self> {
        let player = ctx.player?;
        let slot = player.player_selected_slot().filter(|slot| *slot < 9)?;
        let before = player.player_inventory_stack(slot)?;
        let current = Stack::parse(&before)?;
        if !ctx.main_hand || !current.same_item(item) || current.count != item.count {
            return None;
        }
        Some(Self {
            player,
            world: ctx.world,
            slot,
            before,
            item: current,
            remaining: item.count,
            creative: ctx.creative,
            require_selected: true,
            charge: None,
        })
    }

    /// Some released devices consume the exact hand remainder even in
    /// creative mode, rather than using the Grid's infinite-material policy.
    pub(crate) fn new_consuming(ctx: &UseBlock<'a>, item: &Stack) -> Option<Self> {
        let mut debit = Self::new(ctx, item)?;
        debit.creative = false;
        Some(debit)
    }

    /// A menu deposit owns the displayed physical slot, independent of the
    /// player's current hotbar selection. Never debit the opening remote itself.
    pub(crate) fn from_slot(
        player: Entity<'a>,
        world: World<'a>,
        slot: u32,
        shown: &Stack,
        charge: crate::wireless_energy::Charge,
    ) -> Option<Self> {
        if slot >= 36 || slot == charge.slot {
            return None;
        }
        let mut debit = Self::from_inventory_slot(player, world, slot, shown)?;
        debit.charge = Some(charge);
        Some(debit)
    }

    /// A Storage Monitor repeat insertion owns each exact inventory slot.
    pub(crate) fn from_inventory_slot(
        player: Entity<'a>,
        world: World<'a>,
        slot: u32,
        shown: &Stack,
    ) -> Option<Self> {
        if slot >= 41 {
            return None;
        }
        let before = player.player_inventory_stack(slot)?;
        let current = Stack::parse(&before)?;
        if !current.same_item(shown) || current.count != shown.count {
            return None;
        }
        Some(Self {
            player,
            world,
            slot,
            before,
            remaining: current.count,
            item: current,
            creative: false,
            require_selected: false,
            charge: None,
        })
    }

    pub(crate) fn remaining(&self) -> u32 {
        self.remaining
    }

    pub(crate) fn commit(
        &mut self,
        api: Runtime,
        site: Pos,
        snapshot: &EntitySnapshot,
        replacement: &[u8],
        amount: u32,
    ) -> bool {
        if amount == 0
            || amount > self.remaining
            || (self.require_selected && self.player.player_selected_slot() != Some(self.slot))
        {
            return false;
        }
        let left = self.remaining - amount;
        let after = if self.creative {
            self.before.clone()
        } else if left == 0 {
            Vec::new()
        } else {
            let Some(bytes) = self.item.with_count(left) else {
                return false;
            };
            bytes
        };
        let mut slots = vec![SlotEdit {
            slot: self.slot,
            expected: &self.before,
            replacement: &after,
        }];
        if let Some(charge) = &self.charge {
            slots.push(SlotEdit {
                slot: charge.slot,
                expected: &charge.before,
                replacement: &charge.after,
            });
        }
        let entity = Some(BlockEntityEdit {
            position: site,
            expected: snapshot,
            replacement,
        });
        let committed = if self.slot >= 36 {
            api.player_transactions
                .compare_equipped(self.world, self.player, &slots, entity)
        } else {
            api.player_transactions
                .compare(self.world, self.player, &slots, entity)
        };
        if !committed {
            return false;
        }
        self.before = after;
        self.remaining = left;
        paid(&mut self.charge);
        true
    }

    /// Fill matching stacks first. Simulations are advisory, and every
    /// accepted part is checked against both complete slot images at commit.
    pub(crate) fn deposit_native(&mut self, api: Runtime, endpoint: Endpoint) -> bool {
        if self.creative || self.slot >= 36 {
            return true;
        }
        let Some(player) = self.player.as_player() else {
            return false;
        };
        let Some(container) = api.containers.at(self.world, endpoint.pos, endpoint.face) else {
            return true;
        };
        let Some(size) = container.slots().filter(|size| *size <= 256) else {
            return true;
        };
        let mut state = [UNLOADED_STATE];
        if !self.world.read(&[endpoint.pos], &mut state) || state[0] == UNLOADED_STATE {
            return true;
        }
        for empty in [false, true] {
            for slot in 0..size {
                if self.remaining == 0 {
                    return true;
                }
                let existing = container.stack(slot);
                if existing.is_none() != empty
                    || existing.as_deref().is_some_and(|raw| {
                        Stack::parse(raw).is_none_or(|item| !item.same_item(&self.item))
                    })
                {
                    continue;
                }
                let Some(offered) = crate::mixed_export::native_stack(&self.item, self.remaining)
                else {
                    return false;
                };
                let Some(rest) = container.insert(slot, &offered, true) else {
                    continue;
                };
                let left = if rest.is_empty() {
                    0
                } else {
                    let Some(rest) = Stack::parse(&rest)
                        .filter(|r| r.same_item(&self.item) && r.count < self.remaining)
                    else {
                        continue;
                    };
                    rest.count
                };
                let Ok(count) = u8::try_from(self.remaining - left) else {
                    return false;
                };
                if (self.require_selected && self.player.player_selected_slot() != Some(self.slot))
                    || !api.native_inventory.deposit(
                        self.world,
                        &player,
                        NativeSlotCredit {
                            position: endpoint.pos,
                            state: state[0],
                            slot,
                            face: endpoint.face,
                            count,
                            expected: existing.as_deref().unwrap_or_default(),
                        },
                        (self.slot, &offered),
                        self.charge.as_ref().map(device),
                    )
                {
                    return false;
                }
                self.before = rest;
                self.remaining = left;
                paid(&mut self.charge);
            }
        }
        true
    }
}

fn device(charge: &Charge) -> SlotEdit<'_> {
    SlotEdit {
        slot: charge.slot,
        expected: &charge.before,
        replacement: &charge.after,
    }
}

// Only the first successful transfer pays. Further parts still check the same remote.
fn paid(charge: &mut Option<Charge>) {
    if let Some(charge) = charge {
        charge.before.clone_from(&charge.after);
    }
}

pub(crate) enum Delivery {
    Grid(Option<Charge>),
    Monitor,
}

/// A stack may span slots, barrels and disks. Never retry an already delivered
/// part, including when a later preimage or capacity check fails.
pub(crate) fn withdraw(
    api: Runtime,
    world: World<'_>,
    net: &Network,
    player: &Player<'_>,
    item: &Stack,
    wanted: u32,
    mut delivery: Delivery,
) -> Option<u32> {
    let digital = storage_policy::targets(api, world, net, false)?;
    let external = transfer::external_connections(world, net);
    let mut left = wanted;
    for provider in transfer::providers(&external, &digital, false) {
        if left == 0 {
            break;
        }
        match provider {
            Provider::Physical(endpoint, policy) => {
                if !policy.can_extract || !policy.allows(item) {
                    continue;
                }
                let Some(container) = api.containers.at(world, endpoint.pos, endpoint.face) else {
                    continue;
                };
                let Some(size) = container.slots().filter(|size| *size <= 256) else {
                    continue;
                };
                let mut state = [UNLOADED_STATE];
                if !world.read(&[endpoint.pos], &mut state) || state[0] == UNLOADED_STATE {
                    continue;
                }
                for slot in 0..size {
                    if left == 0 {
                        break;
                    }
                    let Some(source) = container
                        .stack(slot)
                        .as_deref()
                        .and_then(Stack::parse)
                        .filter(|s| s.same_item(item))
                    else {
                        continue;
                    };
                    let count = left.min(source.count);
                    let Some(taken) = container
                        .extract(slot, count, true)
                        .as_deref()
                        .and_then(Stack::parse)
                        .filter(|s| s.same_item(item) && s.count <= count)
                    else {
                        continue;
                    };
                    let Ok(count) = u8::try_from(taken.count) else {
                        continue;
                    };
                    let guard = match &delivery {
                        Delivery::Grid(charge) => charge.as_ref().map(device),
                        Delivery::Monitor => None,
                    };
                    if !api.native_inventory.withdraw(
                        world,
                        player,
                        NativeSlotDebit {
                            position: endpoint.pos,
                            state: state[0],
                            slot,
                            face: endpoint.face,
                            count,
                            expected: &source.raw,
                        },
                        guard,
                    ) {
                        return (left < wanted).then_some(wanted - left);
                    }
                    left -= taken.count;
                    if let Delivery::Grid(charge) = &mut delivery {
                        paid(charge);
                    }
                }
            }
            Provider::Digital(target) => {
                let Some((snapshot, replacement, moved)) =
                    target.prepare_move_as(world, item, left, false, Some(player.name()))
                else {
                    continue;
                };
                let Some(bytes) = item.with_count(moved.accepted) else {
                    return (left < wanted).then_some(wanted - left);
                };
                let committed = match &delivery {
                    Delivery::Grid(charge) => receive_charged(
                        api,
                        player,
                        world,
                        target.site,
                        &snapshot,
                        &replacement,
                        &bytes,
                        charge.as_ref(),
                    ),
                    Delivery::Monitor => player
                        .with_entity_context(|_, entity| {
                            api.block_overflow_give.give_block(
                                world,
                                entity,
                                &bytes,
                                BlockEntityEdit {
                                    position: target.site,
                                    expected: &snapshot,
                                    replacement: &replacement,
                                },
                            )
                        })
                        .unwrap_or(false),
                };
                if !committed {
                    return (left < wanted).then_some(wanted - left);
                }
                left -= moved.accepted;
                if let Delivery::Grid(charge) = &mut delivery {
                    paid(charge);
                }
            }
        }
    }
    Some(wanted - left)
}

/// Plan delivery into matching stacks first, then empty main-inventory slots.
/// Never publish a partial edit when the full request cannot fit.
fn plan(inventory: &[Option<Vec<u8>>], item: &Stack, limit: u32) -> Option<Vec<Edit>> {
    let (edits, moved) = plan_up_to(inventory, item, limit)?;
    (moved == item.count).then_some(edits)
}

/// Like player inventory insertion, first fill matching stacks, then empty
/// slots, retaining any remainder in the original participant.
pub(crate) fn plan_up_to(
    inventory: &[Option<Vec<u8>>],
    item: &Stack,
    limit: u32,
) -> Option<(Vec<Edit>, u32)> {
    if limit == 0 {
        return None;
    }
    let mut left = item.count;
    let mut edits = Vec::new();
    for (slot, before) in inventory.iter().enumerate() {
        let Some(before) = before else { continue };
        let Some(current) = Stack::parse(before) else {
            continue;
        };
        if !current.same_item(item) {
            continue;
        }
        let moved = left.min(limit.saturating_sub(current.count));
        if moved == 0 {
            continue;
        }
        edits.push(Edit {
            slot: slot as u32,
            before: before.clone(),
            after: current.with_count(current.count + moved)?,
        });
        left -= moved;
        if left == 0 {
            return Some((edits, item.count));
        }
    }
    for (slot, before) in inventory.iter().enumerate() {
        if before.is_some() {
            continue;
        }
        let moved = left.min(limit);
        edits.push(Edit {
            slot: slot as u32,
            before: Vec::new(),
            after: item.with_count(moved)?,
        });
        left -= moved;
        if left == 0 {
            return Some((edits, item.count));
        }
    }
    (left < item.count).then_some((edits, item.count - left))
}

/// Atomically publish a partial delivery with a matching entity edit.
/// The replacement is computed only for the actually available inventory
/// capacity; a failed preimage comparison leaves both participants alone.
pub(crate) fn receive_up_to(
    api: Runtime,
    player: &Player<'_>,
    world: World<'_>,
    site: Pos,
    snapshot: &EntitySnapshot,
    item: &Stack,
    replacement: impl FnOnce(u32) -> Option<Vec<u8>>,
) -> u32 {
    let Some(limit) = item
        .with_count(1)
        .and_then(|one| api.stacks.info(&one))
        .map(|info| info.max_count)
    else {
        return 0;
    };
    player
        .with_entity_context(|_, entity| {
            let inventory: Vec<_> = (0..36)
                .map(|slot| entity.player_inventory_stack(slot))
                .collect();
            let Some((edits, moved)) = plan_up_to(&inventory, item, limit) else {
                return 0;
            };
            let Some(replacement) = replacement(moved) else {
                return 0;
            };
            let slots: Vec<_> = edits
                .iter()
                .map(|edit| SlotEdit {
                    slot: edit.slot,
                    expected: &edit.before,
                    replacement: &edit.after,
                })
                .collect();
            if api.player_transactions.compare(
                world,
                entity,
                &slots,
                Some(BlockEntityEdit {
                    position: site,
                    expected: snapshot,
                    replacement: &replacement,
                }),
            ) {
                moved
            } else {
                0
            }
        })
        .unwrap_or(0)
}

pub(crate) fn receive(
    api: Runtime,
    player: &Player<'_>,
    world: World<'_>,
    site: Pos,
    snapshot: &EntitySnapshot,
    replacement: &[u8],
    bytes: &[u8],
) -> bool {
    receive_charged(api, player, world, site, snapshot, replacement, bytes, None)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn receive_charged(
    api: Runtime,
    player: &Player<'_>,
    world: World<'_>,
    site: Pos,
    snapshot: &EntitySnapshot,
    replacement: &[u8],
    bytes: &[u8],
    charge: Option<&crate::wireless_energy::Charge>,
) -> bool {
    let Some(item) = Stack::parse(bytes) else {
        return false;
    };
    let Some(limit) = item
        .with_count(1)
        .and_then(|one| api.stacks.info(&one))
        .map(|info| info.max_count)
    else {
        return false;
    };
    player
        .with_entity_context(|_, entity| {
            let inventory: Vec<_> = (0..36)
                .map(|slot| entity.player_inventory_stack(slot))
                .collect();
            let Some(edits) = plan(&inventory, &item, limit) else {
                return false;
            };
            let mut slots: Vec<_> = edits
                .iter()
                .map(|edit| SlotEdit {
                    slot: edit.slot,
                    expected: &edit.before,
                    replacement: &edit.after,
                })
                .collect();
            if let Some(charge) = charge {
                if slots.iter().any(|edit| edit.slot == charge.slot) {
                    return false;
                }
                slots.push(SlotEdit {
                    slot: charge.slot,
                    expected: &charge.before,
                    replacement: &charge.after,
                });
            }
            api.player_transactions.compare(
                world,
                entity,
                &slots,
                Some(BlockEntityEdit {
                    position: site,
                    expected: snapshot,
                    replacement,
                }),
            )
        })
        .unwrap_or(false)
}
