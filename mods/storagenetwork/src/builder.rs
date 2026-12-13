use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    containers,
    content::{self, Content},
    fluid_world,
    interaction::{BlockAttackStart, PreUseRay},
    player_transactions::{self, SlotEdit},
};

use crate::{OPERATIONS, RUNTIME, blocks, comparator, inventory, picker, stack::Stack, topology};

const ID: &str = "storagenetwork:builder_remote";
const BLOCK_STATE: &str = "blockstate";
type Compound = HashMap<String, Value>;

pub fn select(ctx: &BlockAttackStart<'_>) -> bool {
    let Some(held) = Stack::parse(ctx.stack_nbt).filter(|held| held.id == ID) else {
        return false;
    };
    if let Some(name) = save_selection(ctx, held)
        && let Some(player) = ctx.player.as_player()
    {
        player.action_bar(&name);
    }
    true
}

fn save_selection(ctx: &BlockAttackStart<'_>, held: Stack) -> Option<String> {
    let api = RUNTIME.get()?;
    let state = api.content.describe_state(ctx.state)?;
    let mut stack = held.key;
    let Value::Compound(components) = stack
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    let Value::Compound(custom) = components
        .entry("minecraft:custom_data".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    custom.insert(BLOCK_STATE.into(), Value::Compound(encode_state(&state)?));
    stack.insert("count".into(), Value::Int(i32::try_from(held.count).ok()?));
    let replacement = fastnbt::to_bytes(&stack).ok()?;
    let slot = ctx.player.player_selected_slot()?;
    player_transactions::require()
        .ok()?
        .compare(
            ctx.world,
            ctx.player,
            &[SlotEdit {
                slot,
                expected: ctx.stack_nbt,
                replacement: &replacement,
            }],
            None,
        )
        .then_some(state)
}

fn encode_state(state: &str) -> Option<Compound> {
    let (id, properties) = state.split_once('[').unwrap_or((state, ""));
    let mut encoded = Compound::from([("Name".into(), Value::String(id.into()))]);
    if !properties.is_empty() {
        let entries = properties
            .strip_suffix(']')?
            .split(',')
            .map(|entry| {
                let (name, value) = entry.split_once('=')?;
                Some((name.into(), Value::String(value.into())))
            })
            .collect::<Option<Compound>>()?;
        encoded.insert("Properties".into(), Value::Compound(entries));
    }
    Some(encoded)
}

fn selected_state(content: Content, held: &Stack) -> Option<u32> {
    let Value::Compound(components) = held.key.get("components")? else {
        return None;
    };
    let Value::Compound(custom) = components.get("minecraft:custom_data")? else {
        return None;
    };
    let Value::Compound(selected) = custom.get(BLOCK_STATE)? else {
        return None;
    };
    let Value::String(id) = selected.get("Name")? else {
        return None;
    };
    let Some(raw) = selected.get("Properties") else {
        return content.state(id);
    };
    let Value::Compound(raw) = raw else {
        return None;
    };
    let properties = raw
        .iter()
        .map(|(name, value)| {
            let Value::String(value) = value else {
                return None;
            };
            Some(format!("{name}={value}"))
        })
        .collect::<Option<Vec<_>>>()?;
    content.state(&format!("{id}[{}]", properties.join(",")))
}

pub fn use_remote(ctx: &PreUseRay<'_>) -> bool {
    let Some(held) = (ctx.main_hand && ctx.may_build)
        .then(|| Stack::parse(ctx.stack_nbt))
        .flatten()
        .filter(|held| held.id == ID)
    else {
        return false;
    };
    place(ctx, &held).is_some()
}

fn place(ctx: &PreUseRay<'_>, held: &Stack) -> Option<()> {
    let (clicked, face) = ctx.block?;
    let api = RUNTIME.get().copied()?;
    let mut clicked_state = [content::UNLOADED_STATE];
    if !ctx.world.read(&[clicked], &mut clicked_state)
        || blocks::kind(api.content, clicked_state[0])
            .is_some_and(|(block, _)| block.role == topology::Role::Root)
    {
        return None;
    }
    let build_at = topology::neighbor(clicked, face)?;
    let before = fluid_world::require().ok()?.inspect(ctx.world, build_at)?;
    if !before.liquid_block
        && !matches!(
            api.content.describe_state(before.state)?.as_str(),
            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
        )
    {
        return None;
    }
    let after = selected_state(api.content, held)?;
    let item = api.content.block_item(after)?;
    let (dimension, root) = picker::binding(held)?;
    let player = ctx.player.as_player()?;
    let _guard = OPERATIONS.try_lock().ok()?;
    let net = (ctx.world.dimension_id() == Some(dimension.as_str())
        && crate::is_entry_point(api, ctx.world, root, true))
    .then(|| crate::graph(api, ctx.world, root).ok())
    .flatten();
    let Some(net) = net else {
        player.action_bar("Storage network not found");
        return Some(());
    };
    let mut store = inventory::Live {
        api: api.containers,
        transfers: api.transfers,
        mixed: api.mixed,
        world: ctx.world,
    };
    let entries = inventory::list(&mut store, &net)?;
    let native = api.content.describe_state(after)?.starts_with("minecraft:");
    let place = containers::require_native_container_deliveries().ok()?;
    let withdraw = containers::require_native_container_cell_withdraw().ok()?;
    let mut available = false;
    for entry in entries.iter().filter(|entry| entry.item.id == item) {
        available = true;
        let destination = (build_at, before.state, after);
        let applied = if entry.endpoint.is_cradle() {
            let Some(edit) =
                crate::cradle::plan(ctx.world, entry.endpoint.target, &entry.item, 1, false)
            else {
                continue;
            };
            let moved = entry.item.with_count(1)?;
            edit.settle(
                ctx.world,
                containers::require_content_inventory_transfer().is_ok_and(|transfer| {
                    transfer.place(ctx.world, &player, edit.participant(), &moved, destination)
                }),
            )
        } else {
            let Some(debit) = inventory::native_debit(ctx.world, entry, 1) else {
                continue;
            };
            if native {
                place.place(ctx.world, &player, debit, destination)
            } else {
                withdraw.to_cell(ctx.world, &player, debit, destination)
            }
        };
        if applied {
            comparator::mark(ctx.world, root);
            return Some(());
        }
    }
    if !available {
        player.action_bar("Item not found in Storage Network");
    }
    Some(())
}
