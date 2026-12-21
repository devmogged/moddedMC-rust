//! Ordinary player-inventory secondary clicks involving an owned item and its saved archive.
use std::mem::size_of;

use moddedmc_api::abi::{self, Reg, Str, code};
use pumpkin_core::entity::player::{
    Player,
    secondary_inventory::{self, SecondaryInventoryHook, SecondaryInventoryPress},
};
use pumpkin_data::{data_component_impl::CustomDataImpl, item_stack::ItemStack};
use pumpkin_nbt::{compound::NbtCompound, tag::NbtTag};

use super::{decode, register};
use crate::{crafting::saved_stack, native, player_transactions, saved_data};

#[derive(Clone)]
pub struct Rule {
    owner: &'static str,
    item: String,
    slot_item: Option<String>,
    key: u64,
    callback: abi::InventoryArchiveClickFn,
}

static RULES: native::HookList<Rule> = native::HookList::new();
pub static TABLE: abi::StackInteractionsV3 = abi::StackInteractionsV3 {
    v2: abi::StackInteractionsV2 {
        v1: abi::StackInteractionsV1 {
            size: size_of::<abi::StackInteractionsV3>(),
            register,
        },
        register_archive: stage,
    },
    register_fresh_pair: stage_pair,
};

unsafe extern "C" fn stage(
    reg: Reg,
    item: Str,
    key: u64,
    callback: abi::InventoryArchiveClickFn,
) -> i32 {
    // SAFETY: both inputs are lent by the registrar for this call.
    add(
        unsafe { native::staging(reg) },
        unsafe { item.str() },
        None,
        key,
        callback,
    )
}

unsafe extern "C" fn stage_pair(
    reg: Reg,
    cursor: Str,
    slot: Str,
    key: u64,
    callback: abi::InventoryArchiveClickFn,
) -> i32 {
    // SAFETY: both ordered IDs and the registrar are borrowed for this call.
    let (staging, cursor, slot) = unsafe { (native::staging(reg), cursor.str(), slot.str()) };
    if cursor == slot || !staging.content_items.iter().any(|i| i.id == slot) {
        return code::INVALID_DEFINITION;
    }
    add(staging, cursor, Some(slot), key, callback)
}

fn add(
    staging: &mut crate::Staging<'_>,
    item: &str,
    slot: Option<&str>,
    key: u64,
    callback: abi::InventoryArchiveClickFn,
) -> i32 {
    let Some(owner) = crate::module(staging.mod_idx) else {
        return code::INVALID_DEFINITION;
    };
    if !staging.saved_keys.iter().any(|(k, _)| *k == key)
        || !staging.content_items.iter().any(|i| i.id == item)
    {
        return code::INVALID_DEFINITION;
    }
    let rules = &mut staging.pre_actions.archive_clicks;
    if rules
        .iter()
        .any(|r| r.item == item && r.slot_item.as_deref() == slot)
    {
        return code::DUPLICATE_ID;
    }
    rules.push(Rule {
        owner: owner.id,
        item: item.to_owned(),
        slot_item: slot.map(str::to_owned),
        key,
        callback,
    });
    code::OK
}

pub fn commit(rules: &[Rule]) {
    for rule in rules {
        if !RULES.push_if_installed(rule.clone(), || {
            secondary_inventory::install(SecondaryInventoryHook { interested, settle })
        }) {
            tracing::error!("moddedmc: ordinary inventory archive hook is already installed");
        }
    }
}

fn interested(cursor: &ItemStack, slot: &ItemStack) -> bool {
    RULES.snapshot().is_some_and(|rules| {
        rules.iter().any(|r| {
            r.slot_item.as_ref().map_or_else(
                || cursor.item.has_id(&r.item) || slot.item.has_id(&r.item),
                |other| cursor.item.has_id(&r.item) && slot.item.has_id(other),
            )
        })
    })
}

struct Change {
    cursor: ItemStack,
    slot: ItemStack,
    archive: Vec<u8>,
}

unsafe extern "C" fn emit(
    ctx: *mut std::ffi::c_void,
    cursor: Str,
    slot: Str,
    archive: Str,
) -> bool {
    // SAFETY: settle lends this result to one synchronous proposal.
    let out = unsafe { &mut *ctx.cast::<Option<Change>>() };
    if out.is_some()
        || archive.len > abi::MAX_SAVED_DATA_BYTES
        || cursor.len > abi::MAX_STACK_BYTES
        || slot.len > abi::MAX_STACK_BYTES
        || (archive.len != 0 && archive.ptr.is_null())
        || (cursor.len != 0 && cursor.ptr.is_null())
        || (slot.len != 0 && slot.ptr.is_null())
    {
        return false;
    }
    let (Some(cursor), Some(slot)) = (decode(cursor), decode(slot)) else {
        return false;
    };
    // SAFETY: the bounded, non-null archive is copied before the callback returns.
    let archive = unsafe { archive.bytes() }.to_vec();
    *out = Some(Change {
        cursor,
        slot,
        archive,
    });
    true
}

const fn retained(before: &ItemStack, after: &ItemStack) -> bool {
    after.is_empty() || (before.item.id == after.item.id && after.item_count <= before.item_count)
}

// Only the registered item can rewrite its own components. A partial payment must
// leave the exact original variant on the other physical participant.
fn paid_remainder(before: &ItemStack, after: &ItemStack) -> bool {
    after.is_empty() || before.are_items_and_components_equal(after)
}

// Reconstruct from the actual stack, not from caller-supplied decoration. The only new
// component permitted is the registered item's bounded, previously absent native payload.
fn newly_bound(before: &ItemStack, after: &ItemStack) -> bool {
    const KEY: &str = "moddedmc:data";
    if before.item_count != 1 || after.item_count != 1 || before.item.id != after.item.id {
        return false;
    }
    let mut custom = before
        .get_data_component::<CustomDataImpl>()
        .map_or_else(NbtCompound::new, |v| v.data.clone());
    if custom.child_tags.contains_key(KEY) {
        return false;
    }
    let Some(raw) = after
        .get_data_component::<CustomDataImpl>()
        .and_then(|v| v.data.get_byte_array(KEY))
    else {
        return false;
    };
    if raw.is_empty() || raw.len() > abi::MAX_STACK_DATA {
        return false;
    }
    custom.put(KEY, NbtTag::ByteArray(raw.to_vec().into_boxed_slice()));
    let mut expected = before.clone();
    expected.set_data_component(CustomDataImpl::new(custom));
    expected.are_equal(after)
}

fn settle(player: &Player, mut press: SecondaryInventoryPress<'_, '_, '_>) -> bool {
    let Ok(physical_slot) = u32::try_from(press.physical_slot) else {
        return true;
    };
    let Some(rules) = RULES.snapshot() else {
        return false;
    };
    let (Some(cursor), Some(slot)) = (saved_stack(press.cursor), saved_stack(press.clicked)) else {
        return true;
    };
    let (cursor_item, slot_item) = (press.cursor.item, press.clicked.item);
    let pair = rules
        .iter()
        .filter(|r| {
            r.slot_item
                .as_ref()
                .is_some_and(|id| cursor_item.has_id(&r.item) && slot_item.has_id(id))
        })
        .map(|r| (r, true));
    let singles = [(press.cursor.item, true), (press.clicked.item, false)]
        .into_iter()
        .flat_map(|(item, on_cursor)| {
            rules
                .iter()
                .filter(move |r| r.slot_item.is_none() && item.has_id(&r.item))
                .map(move |r| (r, on_cursor))
        });
    for (rule, on_cursor) in pair.chain(singles) {
        let Some((key, prior)) =
            saved_data::owned_archive_image(&player.world(), rule.owner, rule.key)
        else {
            return true;
        };
        let mut result: Option<Change> = None;
        // SAFETY: all canonical images and the single result sink live through this pure callback.
        let decision = unsafe {
            (rule.callback)(
                Str::new(player.gameprofile.id.as_bytes()),
                physical_slot,
                Str::new(&cursor),
                Str::new(&slot),
                on_cursor,
                prior.is_some(),
                Str::new(prior.as_deref().unwrap_or_default()),
                (&raw mut result).cast(),
                emit,
            )
        };
        if decision == 0 && result.is_none() {
            continue;
        }
        let Some(change) = result.filter(|c| {
            decision == 2
                && retained(press.cursor, &c.cursor)
                && retained(press.clicked, &c.slot)
                && if rule.slot_item.is_some() {
                    newly_bound(press.cursor, &c.cursor) && newly_bound(press.clicked, &c.slot)
                } else if on_cursor {
                    paid_remainder(press.clicked, &c.slot)
                } else {
                    paid_remainder(press.cursor, &c.cursor)
                }
                && prior.as_ref() != Some(&c.archive)
                && !(press.cursor.are_equal(&c.cursor) && press.clicked.are_equal(&c.slot))
        }) else {
            return true;
        };
        let _committed = player_transactions::settle_secondary_pair(
            player,
            &mut press,
            player_transactions::ArchivePair {
                key,
                before: prior,
                after: change.archive,
                cursor: change.cursor,
                slot: change.slot,
            },
        );
        // A refused comparison consumes this admitted gesture too. Never apply a vanilla fallback.
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_data::item::Item;

    #[test]
    fn fresh_pair_adds_only_one_identity_to_each_original_singleton() {
        let mut offered = ItemStack::new(1, &Item::PAPER);
        offered.set_custom_name("Camp linker".into());
        let mut tags = NbtCompound::new();
        tags.put("Trail", NbtTag::Int(840));
        offered.set_data_component(CustomDataImpl::new(tags.clone()));
        let mut bound = offered.clone();
        tags.put("moddedmc:data", NbtTag::ByteArray(Box::new([1, 2])));
        bound.set_data_component(CustomDataImpl::new(tags));
        assert!(newly_bound(&offered, &bound));
        assert!(!newly_bound(&bound, &bound));
        assert!(!newly_bound(&offered, &offered));
        let mut wrong = bound.clone();
        wrong.set_custom_name("Other linker".into());
        assert!(!newly_bound(&offered, &wrong));
        wrong = bound.clone();
        wrong.item_count = 2;
        assert!(!newly_bound(&offered, &wrong));
        let mut different_tag = NbtCompound::new();
        different_tag.put("moddedmc:data", NbtTag::ByteArray(Box::new([1, 2])));
        wrong = bound;
        wrong.set_data_component(CustomDataImpl::new(different_tag));
        assert!(!newly_bound(&offered, &wrong));
    }

    #[test]
    fn archive_click_cannot_mint_or_substitute_a_physical_participant() {
        let three = ItemStack::new(3, &Item::DIAMOND);
        assert!(retained(&three, &ItemStack::new(2, &Item::DIAMOND)));
        assert!(retained(&three, ItemStack::EMPTY));
        assert!(!retained(&three, &ItemStack::new(4, &Item::DIAMOND)));
        assert!(!retained(&three, &ItemStack::new(1, &Item::EMERALD)));
        let mut marked = ItemStack::new(2, &Item::DIAMOND);
        marked.set_custom_name("paid batch".to_owned());
        let mut original = marked.clone();
        original.item_count = 3;
        assert!(paid_remainder(&original, &marked));
        assert!(!paid_remainder(
            &original,
            &ItemStack::new(2, &Item::DIAMOND)
        ));
    }
}
