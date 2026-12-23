use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Player, containers,
    content::{self, Content, World, WorldExtension, loaded_worlds},
    interaction::{Interaction, InteractionExtension, PreUseRay},
};

use crate::{
    OPERATIONS, RUNTIME, Runtime, comparator, inventory, stack::Stack, terminal_open,
    topology::Network,
};

const ID: &str = "storagenetwork:picker_remote";

pub fn require(content: Content, interaction: Interaction) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::Survival)?;
    interaction.require_extension(InteractionExtension::PreUseRay)?;
    containers::require_native_container_deliveries()?;
    loaded_worlds::require()?;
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
    let mut deferred = false;
    let amount = crate::with_remote(api, &dimension, root, |master, net| {
        if terminal_open::tool_needs_tick(ctx.world, net) {
            terminal_open::tool(
                ctx,
                &player,
                root,
                &held,
                state[0],
                terminal_open::Tool::Picker {
                    item: item.clone(),
                    sneaking: ctx.sneaking,
                },
            )?;
            deferred = true;
            Some(0)
        } else {
            request(api, master, net, &player, &item, ctx.sneaking, false)
        }
    });
    if !deferred {
        feedback(&player, amount);
    }
    true
}

fn feedback(player: &Player<'_>, amount: Option<u32>) {
    player.action_bar(match amount {
        None => "Storage network not found",
        Some(0) => "Item not found in Storage Network",
        Some(_) => "Found item in Storage Network",
    });
}

pub(crate) fn finish(
    api: Runtime,
    world: World<'_>,
    net: &Network,
    player: &Player<'_>,
    item: &str,
    sneaking: bool,
) {
    feedback(
        player,
        request(api, world, net, player, item, sneaking, true),
    );
}

fn request(
    api: Runtime,
    world: World<'_>,
    net: &Network,
    player: &Player<'_>,
    item: &str,
    sneaking: bool,
    serial: bool,
) -> Option<u32> {
    containers::require_native_container_deliveries().ok()?;
    let store = crate::live(api, world);
    let entries = if serial {
        inventory::terminal_list(&store, net)?
    } else {
        inventory::linked_list(&store, net)?
    };
    let mut matching = entries.iter().filter(|entry| entry.item.id == item);
    let mut amount = 0;
    if let Some(first) = matching.next() {
        let limit = if sneaking {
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
            amount += if serial {
                inventory::deliver_terminal_entry(api, world, player, entry, limit - amount)
            } else {
                inventory::deliver_entry(api, world, player, entry, limit - amount)
            };
        }
    }
    if amount > 0 {
        comparator::mark_root(&net.root);
    }
    Some(amount)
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
