//! Fluid Hatch. Plan against the attached face, then settle the controller and hand together.
use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    Pos,
    content::EntitySnapshot,
    interaction::{BlockUseResult, UseBlock},
    player_transactions::{self, BlockEntityEdit, SlotEdit},
};

use super::{
    addon_tanks, basin_tanks::BasinTanks, cei_drain, cei_lantern, cei_printer,
    flow_runtime::EndpointKind, item_drain, item_fluid, network::FluidHandler,
    pipe_connection::FluidStack, runtime, smart_tank, spout, tank::TankInventory, tank_runtime,
};
use crate::{
    CONTENT, DIRECTIONS, STACKS, WRENCH,
    belt_inventory::{count, with_count},
    belt_tunnel::shift,
    filtering::{self, Filter},
    item_hatch,
    processing_recipes::{self, item_id},
};

type Tag = HashMap<String, Value>;

pub(super) fn use_block(ctx: &mut UseBlock<'_>) -> BlockUseResult {
    let Some(selector) = CONTENT.get().and_then(|c| c.describe_state(ctx.state)) else {
        return BlockUseResult::Pass;
    };
    let Some(facing) = selector.split(['[', ',', ']']).find_map(|field| {
        let name = field.strip_prefix("facing=")?;
        DIRECTIONS
            .iter()
            .position(|&d| d == name)
            .filter(|i| *i >= 2)
    }) else {
        return BlockUseResult::Pass;
    };
    let facing = facing as u8;
    let raw = ctx.stack.read().unwrap_or_default();
    let hand = fastnbt::from_bytes::<Value>(&raw)
        .ok()
        .filter(|v| count(v) > 0);
    if hand.as_ref().and_then(item_id) == Some(WRENCH) {
        return BlockUseResult::Pass;
    }
    let filter = match item_hatch::fluid_filter(ctx, facing, hand.as_ref()) {
        Err(result) => return result,
        Ok(filter) => filter,
    };
    let Some(hand) = hand else {
        return BlockUseResult::Pass;
    };
    let Some(_) = ctx.player else {
        return BlockUseResult::Consume;
    };
    let target = shift(ctx.position, facing);
    let Some(mut old) = ctx.world.entity_snapshot(target) else {
        return BlockUseResult::Pass;
    };
    let Some(kind) = runtime::endpoint_kind(old.state).filter(|k| k.accessible(facing ^ 1)) else {
        return BlockUseResult::Pass;
    };
    let mut owner = target;
    if kind == EndpointKind::Tank {
        let Some(controller) = tank_runtime::controller(ctx.world, target) else {
            return BlockUseResult::Fail;
        };
        owner = controller;
        if owner != target {
            let Some(controller) = ctx.world.entity_snapshot(owner) else {
                return BlockUseResult::Fail;
            };
            old = controller;
        }
        if crate::with_world(ctx.world, |k| {
            k.fluid_tanks.pending(owner) || k.boilers.active(owner)
        }) {
            return BlockUseResult::Consume;
        }
    }
    let input = with_count(&hand, 1);
    let action = Action {
        input: &input,
        filter: &filter,
        fill_first: ctx.sneaking,
    };
    let Some((next, result, infinite)) = action.plan(kind, target, owner, &old) else {
        return if super::basin_tanks::is_container(&input)
            || processing_recipes::current().is_some_and(|r| r.can_fill(&input))
        {
            BlockUseResult::Consume
        } else {
            BlockUseResult::Pass
        };
    };
    let block = BlockEntityEdit {
        position: owner,
        expected: &old,
        replacement: &next,
    };
    let ok = if infinite && ctx.creative {
        true
    } else if ctx.creative {
        ctx.world.compare_entity(owner, &old, &next)
    } else {
        settle(ctx, &raw, &hand, &result, (!infinite).then_some(block)).unwrap_or(false)
    };
    if ok {
        ctx.world.update_comparator_output(owner);
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    }
}

struct Action<'a> {
    input: &'a Value,
    filter: &'a Filter,
    fill_first: bool,
}

impl Action<'_> {
    fn plan(
        &self,
        kind: EndpointKind,
        target: Pos,
        owner: Pos,
        old: &EntitySnapshot,
    ) -> Option<(Vec<u8>, Value, bool)> {
        let mut data: Tag = fastnbt::from_bytes(&old.nbt).ok()?;
        if kind == EndpointKind::Basin {
            let mut tanks = BasinTanks::load(&data)?;
            let result = [self.fill_first, !self.fill_first]
                .into_iter()
                .find_map(|fill| {
                    if fill {
                        tanks.hatch_outlets().find_map(|tank| self.fill(tank))
                    } else {
                        let (fluid, _) = item_drain::emptying(self.input)?;
                        self.empty(tanks.hatch_inlet(&fluid)?, kind)
                    }
                })?;
            tanks.store(&mut data);
            return Some((fastnbt::to_bytes(&data).ok()?, result, false));
        }
        let mut tank = match kind {
            EndpointKind::Tank => {
                if !runtime::is_tank(old.state)
                    || tank_runtime::controller_from_tag(&data, owner)? != owner
                {
                    return None;
                }
                let tank = tank_runtime::from_tag(&data)?;
                if !tank_runtime::contains(owner, &tank, target) {
                    return None;
                }
                tank
            }
            EndpointKind::Addon(state) => addon_tanks::spec(state)?.load(&data)?,
            EndpointKind::ItemDrain => smart_tank::load(&data, item_drain::CAPACITY)?,
            EndpointKind::CeiDrain(_) => smart_tank::load(&data, cei_drain::CAPACITY)?,
            EndpointKind::CeiLantern(_) => smart_tank::load(&data, cei_lantern::capacity())?,
            EndpointKind::CeiPrinter => smart_tank::load(&data, cei_printer::capacity())?,
            EndpointKind::Spout => smart_tank::load(&data, spout::TANK_CAPACITY)?,
            _ => return None,
        };
        let result = [self.fill_first, !self.fill_first]
            .into_iter()
            .find_map(|fill| {
                if fill {
                    self.fill(&mut tank)
                } else {
                    self.empty(&mut tank, kind)
                }
            })?;
        match kind {
            EndpointKind::Tank => data = tank_runtime::controller_tag(data, &tank),
            EndpointKind::Addon(state) => addon_tanks::spec(state)?.store(&mut data, &tank)?,
            _ if !smart_tank::store(&mut data, &tank) => return None,
            _ => {}
        }
        Some((fastnbt::to_bytes(&data).ok()?, result, tank.is_creative()))
    }

    fn empty(&self, tank: &mut TankInventory, kind: EndpointKind) -> Option<Value> {
        if tank.is_creative() || kind == EndpointKind::ItemDrain {
            return None;
        }
        let free = tank.capacity().checked_sub(tank.amount())?;
        let (fluid, output) = if item_fluid::supported(self.input) {
            item_fluid::drain(self.input, free)?
        } else {
            item_drain::emptying(self.input)?
        };
        if matches!(kind, EndpointKind::CeiLantern(_)) && !cei_lantern::accepts(&fluid.id)
            || !self.filter.matches_fluid(&fluid)
            || fluid.is_empty()
            || tank.fill(&fluid, true) != fluid.amount
        {
            return None;
        }
        (tank.fill(&fluid, false) == fluid.amount).then_some(output)
    }

    fn fill(&self, tank: &mut TankInventory) -> Option<Value> {
        let fluid = tank.fluid()?;
        if !self.filter.matches_fluid(fluid) {
            return None;
        }
        let (amount, output) = self.filled(fluid)?;
        if amount == 0 || amount > tank.amount() {
            return None;
        }
        tank.drain_any(amount, false)?;
        Some(output)
    }

    fn filled(&self, fluid: &FluidStack) -> Option<(u32, Value)> {
        if let Some(book) = processing_recipes::current()
            && let Some((amount, result)) = book.fill(self.input, fluid)
            && amount <= fluid.amount
        {
            return Some((amount, result.finish()));
        }
        item_fluid::fill(self.input, fluid)
            .or_else(|| spout::filled_container(item_id(self.input)?, fluid))
    }
}

fn settle(
    ctx: &UseBlock<'_>,
    before: &[u8],
    hand: &Value,
    result: &Value,
    block: Option<BlockEntityEdit<'_>>,
) -> Option<bool> {
    let player = ctx.player?;
    let selected = player.player_selected_slot()?;
    let slot = if ctx.main_hand { selected } else { 40 };
    let tx = player_transactions::require().ok()?;
    let output = fastnbt::to_bytes(result).ok()?;
    if count(hand) == 1 {
        let edit = SlotEdit {
            slot,
            expected: before,
            replacement: &output,
        };
        return Some(tx.compare(ctx.world, player, &[edit], block));
    }
    let remainder = fastnbt::to_bytes(&with_count(hand, count(hand) - 1)).ok()?;
    let debit = SlotEdit {
        slot,
        expected: before,
        replacement: &remainder,
    };
    let limit = STACKS.get()?.info(&output)?.max_count as i32;
    let destination = [selected, 40]
        .into_iter()
        .chain(0..36)
        .filter(|&s| s != slot)
        .find_map(|s| {
            let bytes = player.player_inventory_stack(s)?;
            let item: Value = fastnbt::from_bytes(&bytes).ok()?;
            let total = count(&item).checked_add(count(result))?;
            if total > limit || !filtering::same_item(&item, result, true) {
                return None;
            }
            Some((s, bytes, fastnbt::to_bytes(&with_count(&item, total)).ok()?))
        })
        .or_else(|| {
            (0..36)
                .find(|&s| s != slot && player.player_inventory_stack(s).is_none())
                .map(|s| (s, Vec::new(), output.clone()))
        });
    if let Some((slot, expected, replacement)) = destination {
        let credit = SlotEdit {
            slot,
            expected: &expected,
            replacement: &replacement,
        };
        Some(tx.compare(ctx.world, player, &[debit, credit], block))
    } else {
        Some(tx.compare_block_drop(ctx.world, player, debit, block?, &output))
    }
}
