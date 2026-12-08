use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, containers,
    content::{self, Content, WorldExtension},
    interaction::{Interaction, InteractionExtension, PreUseRay},
};

use crate::{OPERATIONS, RUNTIME, comparator, inventory, stack::Stack};

const ID: &str = "storagenetwork:picker_remote";

pub fn require(content: Content, interaction: Interaction) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::Survival)?;
    interaction.require_extension(InteractionExtension::PreUseRay)?;
    containers::require_native_container_inventory_withdraw()?;
    Ok(())
}

pub fn use_remote(ctx: &PreUseRay<'_>) -> bool {
    let Some(held) = ctx.main_hand.then(|| Stack::parse(ctx.stack_nbt)).flatten() else {
        return false;
    };
    if held.id != ID {
        return false;
    }
    let Some((clicked, _)) = ctx.block else {
        return false;
    };
    let Some(api) = RUNTIME.get().copied() else {
        return false;
    };
    let mut state = [content::UNLOADED_STATE];
    if !ctx.world.read(&[clicked], &mut state)
        || crate::blocks::kind(api.content, state[0])
            .is_some_and(|(block, _)| block.role == crate::topology::Role::Root)
    {
        return false;
    }
    let Some(item) = api.content.block_item(state[0]) else {
        return false;
    };
    let Some((dimension, root)) = binding(&held) else {
        return false;
    };
    let Some(player) = ctx.player.as_player() else {
        return false;
    };
    let Ok(_guard) = OPERATIONS.try_lock() else {
        return false;
    };
    if ctx.world.dimension_id() != Some(dimension.as_str())
        || !crate::is_entry_point(api, ctx.world, root, true)
    {
        player.action_bar("Storage network not found");
        return true;
    }
    let Ok(net) = crate::graph(api, ctx.world, root) else {
        player.action_bar("Storage network not found");
        return true;
    };
    let mut store = inventory::Live {
        api: api.containers,
        transfers: api.transfers,
        mixed: api.mixed,
        world: ctx.world,
    };
    let Ok(withdraw) = containers::require_native_container_inventory_withdraw() else {
        return false;
    };
    let entries = inventory::list(&mut store, &net).unwrap_or_default();
    let mut matching = entries.iter().filter(|entry| entry.item.id == item);
    let mut amount = 0;
    if let Some(first) = matching.next() {
        let limit = if ctx.sneaking {
            1
        } else {
            api.stacks
                .info(&first.item.raw)
                .map_or(64, |info| info.max_count.min(64))
        };
        for entry in
            std::iter::once(first).chain(matching.filter(|entry| entry.item.same_item(&first.item)))
        {
            if amount == limit {
                break;
            }
            let Some(debit) = inventory::native_debit(ctx.world, entry, limit - amount) else {
                continue;
            };
            let count = debit.count;
            if withdraw.to_inventory(ctx.world, &player, debit) {
                amount += u32::from(count);
            }
        }
    }
    if amount > 0 {
        comparator::mark(ctx.world, root);
        player.action_bar("Found item in Storage Network");
    } else {
        player.action_bar("Item not found in Storage Network");
    }
    true
}

pub(crate) fn binding(held: &Stack) -> Option<(String, moddedmc_api::Pos)> {
    let Value::Compound(components) = held.key.get("components")? else {
        return None;
    };
    let Value::Compound(data) = components.get("minecraft:custom_data")? else {
        return None;
    };
    let Value::ByteArray(binding) = data.get("moddedmc:data")? else {
        return None;
    };
    let bytes: Vec<_> = binding.iter().map(|&b| b as u8).collect();
    crate::decode_binding(&bytes)
}
