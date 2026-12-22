//! Item-specific cursor and slot replacements in ordinary menus.
pub mod archived;

use std::sync::Arc;

use moddedmc_api::abi::{self, Reg, Str, code};
use pumpkin_core::entity::{EntityBase, player::Player};
use pumpkin_data::item_stack::ItemStack;
use pumpkin_inventory::{
    container_click::MouseClick,
    screen_handler::{
        InventoryPlayer, MenuAction, StackInteraction, install_player_stack_interaction,
        install_stack_interaction,
    },
};

use crate::{
    crafting::saved_stack,
    native::{HookList, staging},
    stacks::read_exact_stack,
    valid_resource_id,
};

#[derive(Clone, Copy)]
enum Proposal {
    Legacy(abi::StackInteractionFn),
    World(abi::WorldStackInteractionFn),
}

#[derive(Clone)]
pub struct Rule {
    item: String,
    click: Proposal,
    committed: abi::StackInteractionEventFn,
}

static RULES: HookList<Rule> = HookList::new();
static WORLD_RULES: HookList<Rule> = HookList::new();

pub static TABLE: abi::StackInteractionsV1 = abi::StackInteractionsV1 {
    size: size_of::<abi::StackInteractionsV1>(),
    register,
};

unsafe extern "C" fn register(
    reg: Reg,
    item: Str,
    click: abi::StackInteractionFn,
    committed: abi::StackInteractionEventFn,
) -> i32 {
    // SAFETY: the caller lends both the exclusive registrar and item identifier.
    let (staging, item) = unsafe { (staging(reg), item.str()) };
    add(staging, item, Proposal::Legacy(click), committed)
}

unsafe extern "C" fn register_world(
    reg: Reg,
    item: Str,
    click: abi::WorldStackInteractionFn,
    committed: abi::StackInteractionEventFn,
) -> i32 {
    // SAFETY: the caller lends both the exclusive registrar and item identifier.
    let (staging, item) = unsafe { (staging(reg), item.str()) };
    if !crate::content::staged_owns_item(staging, item) {
        return code::INVALID_DEFINITION;
    }
    add(staging, item, Proposal::World(click), committed)
}

fn add(
    staging: &mut crate::Staging<'_>,
    item: &str,
    click: Proposal,
    committed: abi::StackInteractionEventFn,
) -> i32 {
    if !valid_resource_id(item) || item == "minecraft:air" {
        return code::INVALID_DEFINITION;
    }
    let rules = &mut staging.pre_actions.stack_interactions;
    if rules.iter().any(|rule| rule.item == item) {
        return code::DUPLICATE_ID;
    }
    rules.push(Rule {
        item: item.into(),
        click,
        committed,
    });
    code::OK
}

pub fn commit(rules: &[Rule]) {
    for rule in rules {
        match rule.click {
            Proposal::Legacy(_) if RULES.push(rule.clone()) => {
                install_stack_interaction(dispatch);
            }
            Proposal::World(_) if WORLD_RULES.push(rule.clone()) => {
                install_player_stack_interaction(dispatch_world);
            }
            _ => {}
        }
    }
}

struct Pair {
    stack: ItemStack,
    other: ItemStack,
    event: u32,
}

fn decode(raw: Str) -> Option<ItemStack> {
    if raw.len == 0 {
        return Some(ItemStack::EMPTY.clone());
    }
    read_exact_stack(raw).filter(|s| !s.is_empty() && s.item_count <= s.get_max_stack_size())
}

unsafe extern "C" fn emit(ctx: *mut std::ffi::c_void, stack: Str, other: Str, event: u32) -> bool {
    // SAFETY: dispatch lends its result slot to the synchronous sink.
    let result = unsafe { &mut *ctx.cast::<Option<Pair>>() };
    if result.is_some() {
        return false;
    }
    let (Some(stack), Some(other)) = (decode(stack), decode(other)) else {
        return false;
    };
    *result = Some(Pair {
        stack,
        other,
        event,
    });
    true
}

fn feedback(callback: abi::StackInteractionEventFn, event: u32) -> MenuAction {
    Arc::new(move |player: &dyn InventoryPlayer| {
        let Some(player) = player.as_any().downcast_ref::<Player>() else {
            return;
        };
        let world = player.world();
        let player: &dyn EntityBase = player;
        let raw = (&raw const player).cast();
        // SAFETY: the world and player remain borrowed for this notification.
        unsafe { callback(Arc::as_ptr(&world).cast(), raw, event) };
    })
}

fn dispatch(cursor: &ItemStack, slot: &ItemStack, button: &MouseClick) -> Option<StackInteraction> {
    let rules = RULES.snapshot()?;
    dispatch_rules(&rules, None, cursor, slot, button)
}

fn dispatch_world(
    player: &dyn InventoryPlayer,
    cursor: &ItemStack,
    slot: &ItemStack,
    button: &MouseClick,
) -> Option<StackInteraction> {
    let rules = WORLD_RULES.snapshot()?;
    dispatch_rules(&rules, Some(player), cursor, slot, button)
}

fn dispatch_rules(
    rules: &[Rule],
    player: Option<&dyn InventoryPlayer>,
    cursor: &ItemStack,
    slot: &ItemStack,
    button: &MouseClick,
) -> Option<StackInteraction> {
    for (stack, other, on_cursor) in [(cursor, slot, true), (slot, cursor, false)] {
        if stack.is_empty() {
            continue;
        }
        for rule in rules.iter().filter(|r| stack.item.has_id(&r.item)) {
            let saved = saved_stack(stack)?;
            let other = if other.is_empty() {
                Vec::new()
            } else {
                saved_stack(other)?
            };
            let mut result: Option<Pair> = None;
            let ctx = (&raw mut result).cast();
            let secondary = *button == MouseClick::Right;
            let (a, b) = (Str::new(&saved), Str::new(&other));
            // SAFETY: both stack images, the optional actor's world and the
            // result slot are borrowed through this synchronous proposal.
            unsafe {
                match rule.click {
                    Proposal::Legacy(click) => click(a, b, on_cursor, secondary, ctx, emit),
                    Proposal::World(click) => {
                        let world = player?.as_any().downcast_ref::<Player>()?.world();
                        click(
                            Arc::as_ptr(&world).cast(),
                            a,
                            b,
                            on_cursor,
                            secondary,
                            ctx,
                            emit,
                        );
                    }
                }
            }
            if let Some(Pair {
                stack,
                other,
                event,
            }) = result
            {
                let (cursor, slot) = if on_cursor {
                    (stack, other)
                } else {
                    (other, stack)
                };
                return Some(StackInteraction {
                    cursor,
                    slot,
                    after_commit: (event != 0).then(|| feedback(rule.committed, event)),
                });
            }
        }
    }
    None
}
