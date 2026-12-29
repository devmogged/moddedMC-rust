//! Fluid Hatch. Plan against the attached face, then settle the controller and hand together.
use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    Pos,
    content::EntitySnapshot,
    entities::{self, EntitiesExtension},
    fluid_world::{self, FluidIdentity},
    interaction::{BlockUseResult, UseBlock},
    multi_entity_cas::{self, Participant},
    player_transactions::{self, BlockEntityEdit, SlotEdit},
};

use super::{
    addon_tanks, basin_tanks::BasinTanks, cei_drain, cei_lantern, cei_printer,
    flow_runtime::EndpointKind, hose_pulley, item_drain, item_fluid, mounted_transfer,
    network::FluidHandler, pipe_connection::FluidStack, runtime, smart_tank, spout,
    tank::TankInventory, tank_runtime,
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
    if matches!(kind, EndpointKind::Hose(_))
        && let Some(result) = use_retracted_hose(ctx, &raw, &hand, &action, target, kind, &old)
    {
        return result;
    }
    if kind == EndpointKind::Portable
        && let Some(result) = use_docked_bearing(ctx, &hand, &action, target, &old)
    {
        return result;
    }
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

// The released Dragons Plus bucket table owns the exact dye pairs. Do not
// accept a flowing identifier, an unrelated namespace, or a guessed bucket.
fn matches_dye_identity(pair: &FluidIdentity, id: &str, by_bucket: bool) -> bool {
    let Some(color) = pair
        .source
        .strip_prefix("create_dragons_plus:")
        .and_then(|source| source.strip_suffix("_dye"))
        .filter(|color| !color.is_empty())
    else {
        return false;
    };
    pair.bucket == format!("{}_bucket", pair.source)
        && pair.flowing == format!("create_dragons_plus:flowing_{color}_dye")
        && if by_bucket {
            pair.bucket == id
        } else {
            pair.source == id
        }
}

fn registered_dye_identity(id: &str, by_bucket: bool) -> Option<FluidIdentity> {
    let registration = fluid_world::require_registration().ok()?;
    let pair = if by_bucket {
        registration.by_bucket(id)?
    } else {
        registration.by_fluid(id)?
    };
    if !matches_dye_identity(&pair, id, by_bucket) {
        return None;
    }
    let reciprocal = if by_bucket {
        registration.by_fluid(&pair.source)?
    } else {
        registration.by_bucket(&pair.bucket)?
    };
    (pair == reciprocal).then_some(pair)
}

fn registered_dye_permitted(ctx: &UseBlock<'_>) -> bool {
    entities::require().is_ok_and(|entities| {
        entities
            .require_extension(EntitiesExtension::SimulatedPlayer)
            .is_ok()
    }) && ctx
        .player
        .is_some_and(|player| !player.is_simulated_player())
}

fn ordinary_bucket_hand(ctx: &UseBlock<'_>, hand: &Value, registered_dye: bool) -> bool {
    ctx.with_item
        && ctx.main_hand
        && !ctx.sneaking
        && !ctx.creative
        && count(hand) == 1
        && ctx.stack.count() == 1
        && (matches!(
            item_id(hand),
            Some("minecraft:bucket" | "minecraft:water_bucket" | "minecraft:lava_bucket")
        ) || registered_dye
            && item_id(hand).is_some_and(|id| registered_dye_identity(id, true).is_some()))
        && ctx.player.is_some_and(|player| {
            player.may_build()
                && moddedmc_api::mobs::require()
                    .ok()
                    .and_then(|mobs| mobs.game_mode(player))
                    == Some(0)
        })
}

/// This new ordinary Hose branch uses the existing durable held-slot/cell
/// exchange, but only while its live motion and searches are locked idle.
/// Ordinary plain registered Dragons Plus dye buckets use the same existing
/// full-bucket plan. Active hoses, arbitrary containers and the old modes
/// stay unsupported. No world source or moving storage is admitted.
fn use_retracted_hose(
    ctx: &UseBlock<'_>,
    raw: &[u8],
    hand: &Value,
    action: &Action<'_>,
    target: Pos,
    kind: EndpointKind,
    old: &EntitySnapshot,
) -> Option<BlockUseResult> {
    let registered_dye = registered_dye_permitted(ctx);
    if !ordinary_bucket_hand(ctx, hand, registered_dye) {
        return None;
    }
    let committed = crate::with_world(ctx.world, |kinetics| {
        let (next, result) =
            action.plan_retracted_hose(ctx.world, kinetics, target, kind, old, registered_dye)?;
        let block = BlockEntityEdit {
            position: target,
            expected: old,
            replacement: &next,
        };
        Some(settle(ctx, raw, hand, &result, Some(block)).unwrap_or(false))
    });
    Some(match committed {
        Some(true) => {
            ctx.world.update_comparator_output(target);
            BlockUseResult::Success
        }
        Some(false) => BlockUseResult::Fail,
        None => BlockUseResult::Consume,
    })
}

/// A held singleton can exchange through one genuine dock-stalled bearing.
/// The Hatch and stationary port are read-only native cell participants,
/// while the detached moving tank image is the only changed owner.
fn use_docked_bearing(
    ctx: &UseBlock<'_>,
    hand: &Value,
    action: &Action<'_>,
    target: Pos,
    port: &EntitySnapshot,
) -> Option<BlockUseResult> {
    let registered_dye = registered_dye_permitted(ctx);
    if !ordinary_bucket_hand(ctx, hand, registered_dye) {
        return None;
    }
    let player = ctx.player?;
    let committed = crate::with_world(ctx.world, |kinetics| {
        let hatch = ctx
            .world
            .entity_snapshot(ctx.position)
            .filter(|snapshot| snapshot.state == ctx.state)?;
        let filter: Filter = fastnbt::from_bytes(&hatch.nbt).ok()?;
        if fastnbt::to_value(&filter).ok()? != fastnbt::to_value(action.filter).ok()? {
            return None;
        }
        let slot = player.player_selected_slot().filter(|&slot| slot < 9)?;
        let held = player.player_inventory_stack(slot)?;
        if &fastnbt::from_bytes::<Value>(&held).ok()? != hand {
            return None;
        }
        let mut plan =
            mounted_transfer::prepare_hatch(ctx.world, kinetics, target, port.state, |id| {
                registered_dye && registered_dye_identity(id, false).is_some()
            })?;
        let mut tank = plan.tank.clone();
        let result =
            action.plan_ordinary_bucket(&mut tank, EndpointKind::Portable, registered_dye)?;
        let next = plan.complete(target, &tank)?;
        let output = fastnbt::to_bytes(&result).ok()?;
        let bearing = kinetics.get_mut(plan.controller)?.bearing.as_mut()?;
        let committed = multi_entity_cas::require_player().ok()?.compare_player(
            ctx.world,
            player,
            &[SlotEdit {
                slot,
                expected: &held,
                replacement: &output,
            }],
            &[
                Participant {
                    position: ctx.position,
                    expected: &hatch,
                    replacement: &hatch.nbt,
                },
                Participant {
                    position: target,
                    expected: port,
                    replacement: &port.nbt,
                },
                Participant {
                    position: plan.controller,
                    expected: &plan.expected,
                    replacement: &next,
                },
            ],
            None,
        );
        if committed {
            // The native cell was just paid and saved. Keep the existing
            // rendering state and publish only its changed body and dock timer.
            bearing.data = plan.data;
        }
        Some(committed)
    });
    Some(match committed {
        Some(true) => {
            ctx.world.update_comparator_output(target);
            BlockUseResult::Success
        }
        Some(false) => BlockUseResult::Fail,
        None => BlockUseResult::Consume,
    })
}

struct Action<'a> {
    input: &'a Value,
    filter: &'a Filter,
    fill_first: bool,
}

impl Action<'_> {
    fn plan_retracted_hose(
        &self,
        world: moddedmc_api::content::World<'_>,
        kinetics: &crate::kinetics::Kinetics,
        target: Pos,
        kind: EndpointKind,
        old: &EntitySnapshot,
        registered_dye: bool,
    ) -> Option<(Vec<u8>, Value)> {
        let (mut data, mut tank) =
            hose_pulley::retracted_hatch_buffer(world, kinetics, target, old, |id| {
                registered_dye && registered_dye_identity(id, false).is_some()
            })?;
        let result = self.plan_ordinary_bucket(&mut tank, kind, registered_dye)?;
        data.insert("Tank".to_owned(), tank.content_nbt());
        Some((fastnbt::to_bytes(&data).ok()?, result))
    }

    fn plan_plain_bucket_empty(
        &self,
        tank: &mut TankInventory,
        kind: EndpointKind,
        expected_fluid: &str,
    ) -> Option<Value> {
        let before = tank.amount();
        let output = self.empty(tank, kind)?;
        let fluid = tank.fluid()?;
        if fluid.id != expected_fluid
            || fluid.components.is_some()
            || tank.amount().checked_sub(before) != Some(1000)
            || !plain_hose_bucket_result(&output, "minecraft:bucket")
        {
            return None;
        }
        Some(output)
    }

    fn plan_ordinary_bucket(
        &self,
        tank: &mut TankInventory,
        kind: EndpointKind,
        registered_dye: bool,
    ) -> Option<Value> {
        let id = item_id(self.input)?;
        Some(match id {
            "minecraft:water_bucket" | "minecraft:lava_bucket" => {
                self.plan_plain_bucket_empty(tank, kind, item_drain::bucket_fluid(id)?)?
            }
            "minecraft:bucket" => {
                let fluid = tank.fluid()?;
                let registered;
                let expected = match fluid.id.as_str() {
                    "minecraft:water" => "minecraft:water_bucket",
                    "minecraft:lava" => "minecraft:lava_bucket",
                    _ if registered_dye && fluid.components.is_none() => {
                        registered = registered_dye_identity(&fluid.id, false)?;
                        registered.bucket.as_str()
                    }
                    _ => return None,
                };
                if fluid.amount < 1000 || !self.filter.matches_fluid(fluid) {
                    return None;
                }
                // Keep the existing filling priority, but this ordinary
                // bucket path does not execute a stochastic assembly result.
                let recipe_book = processing_recipes::current();
                let (amount, output) = if let Some((amount, result)) = recipe_book
                    .as_ref()
                    .and_then(|book| book.fill(self.input, fluid))
                    && amount <= fluid.amount
                {
                    let processing_recipes::FillingResult::Item(output) = result else {
                        return None;
                    };
                    (amount, output)
                } else {
                    item_fluid::fill(self.input, fluid)
                        .or_else(|| spout::filled_container(id, fluid))?
                };
                if amount != 1000 || !plain_hose_bucket_result(&output, expected) {
                    return None;
                }
                tank.drain_any(amount, false)?;
                output
            }
            _ if registered_dye => {
                let registered = registered_dye_identity(id, true)?;
                self.plan_plain_bucket_empty(tank, kind, &registered.source)?
            }
            _ => return None,
        })
    }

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
            // The hand exchange needs a real product. An empty final assembly
            // may complete in a Spout, but cannot debit a hand through the hatch.
            return result.finish().map(|output| (amount, output));
        }
        item_fluid::fill(self.input, fluid)
            .or_else(|| spout::filled_container(item_id(self.input)?, fluid))
    }
}

/// Only the complete plain bucket image is in this ordinary path.
fn plain_hose_bucket_result(output: &Value, expected: &str) -> bool {
    let Value::Compound(fields) = output else {
        return false;
    };
    fields.len() == 2
        && matches!(fields.get("id"), Some(Value::String(id)) if id == expected)
        && fields.get("count") == Some(&Value::Int(1))
}

fn settle(
    ctx: &UseBlock<'_>,
    before: &[u8],
    hand: &Value,
    result: &Value,
    block: Option<BlockEntityEdit<'_>>,
) -> Option<bool> {
    let tx = player_transactions::require().ok()?;
    let output = fastnbt::to_bytes(result).ok()?;
    let remaining = if count(hand) == 1 {
        Vec::new()
    } else {
        fastnbt::to_bytes(&with_count(hand, count(hand) - 1)).ok()?
    };
    let limit = STACKS.get()?.info(&output)?.max_count as i32;
    Some(
        tx.exchange_held(ctx, before, &remaining, &output, block, |bytes| {
            let item: Value = fastnbt::from_bytes(bytes).ok()?;
            let total = count(&item).checked_add(count(result))?;
            if total > limit || !filtering::same_item(&item, result, true) {
                return None;
            }
            fastnbt::to_bytes(&with_count(&item, total)).ok()
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registered_dye_requires_exact_namespace_source_bucket_and_flowing_pair() {
        let pair = FluidIdentity {
            source: "create_dragons_plus:blue_dye".into(),
            flowing: "create_dragons_plus:flowing_blue_dye".into(),
            bucket: "create_dragons_plus:blue_dye_bucket".into(),
        };
        assert!(matches_dye_identity(&pair, &pair.bucket, true));
        assert!(matches_dye_identity(&pair, &pair.source, false));
        assert!(!matches_dye_identity(&pair, &pair.flowing, false));
        assert!(!matches_dye_identity(
            &pair,
            "create_dragons_plus:red_dye_bucket",
            true
        ));
        let mut wrong = pair.clone();
        wrong.flowing = "create_dragons_plus:flowing_red_dye".into();
        assert!(!matches_dye_identity(&wrong, &wrong.bucket, true));
        let mut foreign = pair;
        foreign.source = "create:blue_dye".into();
        assert!(!matches_dye_identity(&foreign, &foreign.bucket, true));
    }

    #[test]
    fn ordinary_hose_requires_complete_plain_bucket_output() {
        for id in [
            "minecraft:bucket",
            "minecraft:water_bucket",
            "minecraft:lava_bucket",
            "create_dragons_plus:blue_dye_bucket",
        ] {
            let plain = fastnbt::nbt!({"id": id, "count": 1_i32});
            assert!(plain_hose_bucket_result(&plain, id));
            let annotated = fastnbt::nbt!({
                "id": id, "count": 1_i32,
                "components": {"minecraft:custom_data": {"Test": 1_i32}}
            });
            assert!(!plain_hose_bucket_result(&annotated, id));
            let extra = fastnbt::nbt!({"id": id, "count": 1_i32, "components": {}});
            assert!(!plain_hose_bucket_result(&extra, id));
            let narrow_count = fastnbt::nbt!({"id": id, "count": 1_i8});
            assert!(!plain_hose_bucket_result(&narrow_count, id));
            let wrong = fastnbt::nbt!({"id": "minecraft:glass_bottle", "count": 1_i32});
            assert!(!plain_hose_bucket_result(&wrong, id));
        }
    }
}
