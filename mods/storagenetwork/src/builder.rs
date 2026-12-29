use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    Player, Pos, containers,
    content::{self, Content, World},
    fluid_world,
    interaction::{BlockAttackStart, PreUseRay},
    player_transactions::{self, SlotEdit},
};

use crate::{
    OPERATIONS, RUNTIME, Runtime, blocks, comparator, inventory, picker, stack::Stack,
    terminal_open, topology,
};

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

fn save_selection(ctx: &BlockAttackStart<'_>, mut held: Stack) -> Option<String> {
    let api = RUNTIME.get()?;
    let state = api.content.describe_state(ctx.state)?;
    let previous = crate::remote::tooltip_lines(&held.id, Some(&held));
    let Value::Compound(components) = held
        .key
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
    crate::remote::refresh_tooltip(&mut held, &previous)?;
    let replacement = held.with_count(held.count)?;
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
    // The released interaction considers any empty block, but placeStateSafe
    // actually pays only ordinary AIR or a liquid block. Cave/void air never
    // reaches the registered provider debit.
    if !before.liquid_block
        && api.content.describe_state(before.state)?.as_str() != "minecraft:air"
    {
        return None;
    }
    let placement = Placement((build_at, before.state, selected_state(api.content, held)?));
    let (dimension, root) = picker::binding(held)?;
    let player = ctx.player.as_player()?;
    let _guard = OPERATIONS.try_lock().ok()?;
    let found = crate::with_remote(api, &dimension, root, |master, net| {
        // The owner tick lends both local registered handlers and explicit
        // foreign snapshots. Never spend a later native Link before it runs.
        if terminal_open::tool_needs_tick(ctx.world, net) {
            terminal_open::tool(
                ctx,
                &player,
                root,
                held,
                clicked_state[0],
                terminal_open::Tool::Builder(placement),
            )?;
            return Some(true);
        }
        placement.pay(api, ctx.world, master, net, &player, false)
    });
    feedback(&player, found);
    Some(())
}

#[derive(Clone, Copy)]
pub(crate) struct Placement((Pos, u32, u32));

fn feedback(player: &Player<'_>, found: Option<bool>) {
    match found {
        None => player.action_bar("Storage network not found"),
        Some(false) => player.action_bar("Item not found in Storage Network"),
        Some(true) => {}
    }
}

impl Placement {
    pub(crate) fn finish(
        self,
        api: Runtime,
        world: World<'_>,
        net: &topology::Network,
        player: &Player<'_>,
    ) {
        feedback(player, self.pay(api, world, world, net, player, true));
    }

    fn pay(
        self,
        api: Runtime,
        viewer: World<'_>,
        master: World<'_>,
        net: &topology::Network,
        player: &Player<'_>,
        serial: bool,
    ) -> Option<bool> {
        let destination = self.0;
        let item = api.content.block_item(destination.2)?;
        let native = api
            .content
            .describe_state(destination.2)?
            .starts_with("minecraft:");
        let store = crate::live(api, master);
        let entries = if serial {
            inventory::terminal_list(&store, net)?
        } else {
            inventory::linked_list(&store, net)?
        };
        let mut available = false;
        for entry in entries.iter().filter(|entry| entry.item.id == item) {
            available = true;
            let applied = topology::with_storage(master, entry.dimension, |source| {
                let local = source.dimension_id()? == viewer.dimension_id()?;
                if entry.endpoint.is_cradle() {
                    let edit =
                        crate::cradle::plan(source, entry.endpoint.target, &entry.item, 1, false)?;
                    let moved = entry.item.with_count(1)?;
                    let committed = if local {
                        api.linked.content.place(
                            source,
                            player,
                            edit.participant(),
                            &moved,
                            destination,
                        )
                    } else {
                        api.remote_items.place(
                            source,
                            containers::LinkedItemEnd::Content(edit.participant()),
                            &moved,
                            player,
                            destination,
                        )
                    };
                    return Some(edit.settle(source, committed));
                }
                if !local {
                    if serial && let Some(before) = source.entity_snapshot(entry.endpoint.target) {
                        let (owner, paid) = inventory::registered::take_snapshot_slot(
                            source,
                            entry.endpoint,
                            entry.slot,
                            &entry.item,
                            before,
                            1,
                        )?;
                        return Some(api.remote_items.place(
                            source,
                            containers::LinkedItemEnd::Content(owner.at()),
                            &paid.raw,
                            player,
                            destination,
                        ));
                    }
                    let slot = store.in_world(source).native(
                        entry.endpoint,
                        entry.slot,
                        &entry.item.raw,
                    )?;
                    return Some(api.remote_items.place(
                        source,
                        slot,
                        &entry.item.with_count(1)?,
                        player,
                        destination,
                    ));
                }
                if let Some(before) = source.entity_snapshot(entry.endpoint.target) {
                    let (owner, paid) = inventory::registered::take_slot(
                        &store.in_world(source),
                        entry.endpoint,
                        entry.slot,
                        &entry.item,
                        before,
                        1,
                    )?;
                    return Some(api.linked.content.place(
                        source,
                        player,
                        owner.at(),
                        &paid.raw,
                        destination,
                    ));
                }
                let debit = inventory::native_debit(source, entry, 1)?;
                Some(if native {
                    containers::require_native_container_deliveries()
                        .ok()?
                        .place(source, player, debit, destination)
                } else {
                    containers::require_native_container_cell_withdraw()
                        .ok()?
                        .to_cell(source, player, debit, destination)
                })
            });
            if applied == Some(Some(true)) {
                comparator::mark_root(&net.root);
                break;
            }
        }
        Some(available)
    }
}
