use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Player, Pos, containers,
    content::{self, Content, World, WorldExtension, loaded_worlds},
    interaction::{Interaction, InteractionExtension, PreUseRay},
};

use crate::{OPERATIONS, RUNTIME, Runtime, comparator, inventory, stack::Stack};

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
    let amount = loaded_worlds::require().ok().and_then(|worlds| {
        worlds
            .with_world(&dimension, |source| {
                request(api, source, root, &player, &item, ctx.sneaking)
            })
            .flatten()
    });
    player.action_bar(match amount {
        None => "Storage network not found",
        Some(0) => "Item not found in Storage Network",
        Some(_) => "Found item in Storage Network",
    });
    true
}

fn request(
    api: Runtime,
    world: World<'_>,
    root: Pos,
    player: &Player<'_>,
    item: &str,
    sneaking: bool,
) -> Option<u32> {
    if !crate::is_entry_point(api, world, root, true) {
        return None;
    }
    let net = crate::graph(api, world, root).ok()?;
    let mut store = inventory::Live {
        api: api.containers,
        transfers: api.transfers,
        mixed: api.mixed,
        world,
    };
    let withdraw = containers::require_native_container_deliveries().ok()?;
    let entries = inventory::list(&mut store, &net).unwrap_or_default();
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
            if entry.endpoint.is_cradle() {
                if let Some(edit) = crate::cradle::plan(
                    world,
                    entry.endpoint.target,
                    &entry.item,
                    limit - amount,
                    false,
                ) && let Some(moved) = entry.item.with_count(edit.moved)
                    && edit.settle(
                        world,
                        containers::require_content_inventory_transfer().is_ok_and(|transfer| {
                            transfer.to_inventory(world, player, edit.participant(), &moved)
                        }),
                    )
                {
                    amount += edit.moved;
                }
                continue;
            }
            let Some(debit) = inventory::native_debit(world, entry, limit - amount) else {
                continue;
            };
            let count = debit.count;
            if withdraw.to_inventory(world, player, debit) {
                amount += u32::from(count);
            }
        }
    }
    if amount > 0 {
        comparator::mark(world, root);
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
