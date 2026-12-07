//! The placed-tank transfers of the three held tank modes.
use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    content::World,
    entities::Entity,
    interaction::{BlockUseResult, UseBlock, UseOnBlock, UseResult},
    player_actions::{self, ACTION_PRESSED},
    player_transactions::{self, SlotEdit},
};

use crate::{
    API, controller, filters,
    inventory::{Compound, decode_stack},
    links, storage_io,
};

use super::{BUCKET, FLUID, Tank, bucket_effects, columns, is_id, is_state, targets, tier};

const NEXT: &str = "next_mode";
const PREVIOUS: &str = "previous_mode";
const MODE: &str = "sophisticatedstorage:tank_item_mode";
const PORTABLE: &str = "pumpkin:portable_block_entity";

const MODES: &[(&str, &str)] = &[
    ("place_tank", "Place Tank"),
    ("collect_fluid", "Collect Fluid"),
    ("dispense_fluid", "Dispense Fluid"),
];

fn mode(item: &Compound) -> usize {
    let saved = filters::compound(item, "components")
        .and_then(|data| filters::compound(data, "minecraft:custom_data"))
        .map(|data| filters::string(data, MODE, MODES[0].0));
    MODES
        .iter()
        .position(|(id, _)| Some(*id) == saved)
        .unwrap_or(0)
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let actions = player_actions::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for id in super::ids() {
        for (action, direction, title) in [
            (NEXT, "+", "Next Tank Mode"),
            (PREVIOUS, "-", "Previous Tank Mode"),
        ] {
            actions.add(
                registry,
                &format!("{id}_{action}"),
                title,
                &format!("moddedmc:shift_scroll/{id}/{direction}"),
                ACTION_PRESSED,
                crate::storage_tool::scroll,
            )?;
        }
    }
    Ok(())
}

pub(crate) fn cycle(world: World<'_>, entity: Entity<'_>, action: &str) {
    let change = || {
        let slot = entity.player_selected_slot()?;
        let before = entity.player_inventory_stack(slot)?;
        let mut item = decode_stack(&before)?;
        let id = filters::item_id(&item)?;
        if !is_id(id)
            || !action
                .strip_prefix(id)
                .is_some_and(|suffix| suffix.starts_with('_'))
        {
            return None;
        }
        let step = if action.ends_with(NEXT) {
            1
        } else {
            MODES.len() - 1
        };
        let (mode, label) = MODES[(mode(&item) + step) % MODES.len()];
        links::tool_data(&mut item)?.insert(MODE.into(), Value::String(mode.into()));
        let next = fastnbt::to_bytes(&item).ok()?;
        if player_transactions::require().ok()?.compare(
            world,
            entity,
            &[SlotEdit {
                slot,
                expected: &before,
                replacement: &next,
            }],
            None,
        ) {
            entity
                .as_player()?
                .action_bar(&format!("Tank Mode: {label}"));
        }
        Some(())
    };
    let _ = change();
}

fn endpoint(state: u32) -> bool {
    is_state(state) || controller::is_controller(state) || storage_io::is_port(state)
}

pub(crate) fn placement_guard(event: &UseOnBlock<'_>) -> Option<UseResult> {
    if !is_id(event.item) || mode(&decode_stack(&event.stack.read()?)?) == 0 {
        return None;
    }
    let target = event.world.entity_snapshot(event.position);
    (!target.is_some_and(|saved| endpoint(saved.state))).then_some(UseResult::Fail)
}

pub(super) fn transfer(event: &UseBlock<'_>) -> Option<BlockUseResult> {
    if !event.with_item || !endpoint(event.state) {
        return None;
    }
    let before = event.stack.read()?;
    let held = decode_stack(&before)?;
    let id = filters::item_id(&held)?;
    let tier = tier(id)?;
    let mode = mode(&held);
    if mode == 0 {
        return None;
    }
    let player = event.player?;
    if !player.may_build() {
        return Some(BlockUseResult::Fail);
    }
    let dispense = mode == 2;
    let port = storage_io::kind(event.state);
    if (dispense && port == Some(storage_io::OUTPUT))
        || (!dispense && port == Some(storage_io::INPUT))
    {
        return Some(BlockUseResult::Fail);
    }
    let mut one = held.clone();
    one.insert("count".into(), Value::Int(1));
    let mut carried = match links::tool_data(&mut one)?.remove(PORTABLE) {
        Some(Value::Compound(saved)) => Tank::read(&fastnbt::to_bytes(&saved).ok()?)?,
        Some(_) => return Some(BlockUseResult::Fail),
        None => Tank {
            data: Compound::from([("id".into(), Value::String(id.into()))]),
            fluid: String::new(),
            amount: 0,
            tier,
        },
    };
    if carried.tier.id != tier.id {
        return Some(BlockUseResult::Fail);
    }

    let snapshot = event.world.entity_snapshot(event.position)?;
    for tank in targets(event.world, event.position, snapshot) {
        let Some((present, amount, _)) = tank.total() else {
            continue;
        };
        let (fluid, quote) = if dispense {
            (carried.fluid.as_str(), carried.amount.min(BUCKET))
        } else {
            (
                present,
                amount.min(BUCKET).min(tier.capacity - carried.amount),
            )
        };
        if quote == 0 || (!dispense && carried.amount != 0 && carried.fluid != fluid) {
            continue;
        }
        let fluid = fluid.to_owned();
        let Some((moved, edits)) = tank.exchange(&fluid, quote, dispense) else {
            continue;
        };
        if moved == 0 {
            continue;
        }
        if carried.exchange(&fluid, moved, !dispense) != moved {
            return Some(BlockUseResult::Fail);
        }
        let next = encode(one, carried)?;
        if !columns::exchange_hand(event, &before, &held, &next, &edits, false)? {
            return Some(BlockUseResult::Fail);
        }
        for (pos, ..) in edits {
            super::refresh_contents(event.world, pos);
        }
        bucket_effects(event, &fluid, dispense);
        return Some(BlockUseResult::Success);
    }
    Some(BlockUseResult::Fail)
}

fn encode(mut one: Compound, carried: Tank) -> Option<Vec<u8>> {
    if carried.amount == 0 && carried.data.keys().all(|key| key == "id" || key == FLUID) {
        filters::make_compound(&mut one, "components")?.remove("minecraft:max_stack_size");
        fastnbt::to_bytes(&one).ok()
    } else {
        let one = fastnbt::to_bytes(&one).ok()?;
        API.get()?
            .stacks
            .portable_block_entity(&one, &carried.encode()?)
    }
}
