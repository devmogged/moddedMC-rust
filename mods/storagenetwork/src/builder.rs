use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    Player, Pos, containers,
    content::{self, Content, World},
    entities::Entity,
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
    if !before.liquid_block
        && !matches!(
            api.content.describe_state(before.state)?.as_str(),
            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
        )
    {
        return None;
    }
    let placement = Placement {
        clicked,
        clicked_state: clicked_state[0],
        edit: (build_at, before.state, selected_state(api.content, held)?),
    };
    let (dimension, root) = picker::binding(held)?;
    let player = ctx.player.as_player()?;
    let _guard = OPERATIONS.try_lock().ok()?;
    let found = crate::with_remote(api, &dimension, root, |master, net| {
        // A registered local Link cannot run its live handler in the original
        // block-use hook. Do not pay a lower-priority native Link before its
        // registered predecessor has had a chance to quote in the real tick.
        if ctx.world.dimension_id() == Some(dimension.as_str()) && net.local.missing_link {
            let slot = ctx.player.player_selected_slot().filter(|slot| *slot < 9)?;
            terminal_open::builder(
                &player,
                ctx.world,
                root,
                Deferred {
                    slot,
                    held: held.clone(),
                    placement,
                },
            )?;
            return Some(true);
        }
        placement.pay(api, ctx.world, master, net, &player)
    });
    feedback(&player, found);
    Some(())
}

#[derive(Clone, Copy)]
struct Placement {
    clicked: Pos,
    clicked_state: u32,
    edit: (Pos, u32, u32),
}

pub(crate) struct Deferred {
    slot: u32,
    held: Stack,
    placement: Placement,
}

impl Deferred {
    pub(crate) fn run(
        &self,
        api: Runtime,
        world: World<'_>,
        root: Pos,
        actor: Entity<'_>,
    ) -> Option<()> {
        let _guard = OPERATIONS.try_lock().ok()?;
        let player = actor.as_player()?;
        let (dimension, bound) = picker::binding(&self.held)?;
        let held = Stack::parse(&actor.player_inventory_stack(self.slot)?)?;
        let mut clicked = [content::UNLOADED_STATE];
        if actor.player_selected_slot() != Some(self.slot)
            || held.count != self.held.count
            || !held.same_item(&self.held)
            || bound != root
            || world.dimension_id() != Some(dimension.as_str())
            || !world.read(&[self.placement.clicked], &mut clicked)
            || clicked[0] != self.placement.clicked_state
        {
            return None;
        }
        let found = crate::graph(api, world, root).ok().and_then(|net| {
            (net.root.pos == root)
                .then(|| self.placement.pay(api, world, world, &net, &player))
                .flatten()
        });
        feedback(&player, found);
        Some(())
    }
}

fn feedback(player: &Player<'_>, found: Option<bool>) {
    match found {
        None => player.action_bar("Storage network not found"),
        Some(false) => player.action_bar("Item not found in Storage Network"),
        Some(true) => {}
    }
}

impl Placement {
    fn pay(
        self,
        api: Runtime,
        viewer: World<'_>,
        master: World<'_>,
        net: &topology::Network,
        player: &Player<'_>,
    ) -> Option<bool> {
        let destination = self.edit;
        let item = api.content.block_item(destination.2)?;
        let native = api
            .content
            .describe_state(destination.2)?
            .starts_with("minecraft:");
        let store = crate::live(api, master);
        let entries = inventory::linked_list(&store, net)?;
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
