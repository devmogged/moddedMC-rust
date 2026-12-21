//! Ordinary player-inventory secondary clicks involving an owned item and its saved archive.
use std::{mem::size_of, ptr, sync::Arc};

use moddedmc_api::abi::{self, Reg, Str, code};
use pumpkin_core::{
    entity::{
        EntityBase,
        player::{
            Player,
            secondary_inventory::{
                self, SecondaryInventoryHook, SecondaryInventoryOutcome, SecondaryInventoryPress,
            },
        },
    },
    world::World,
};
use pumpkin_data::{data_component_impl::CustomDataImpl, item_stack::ItemStack};
use pumpkin_nbt::{compound::NbtCompound, tag::NbtTag};

use super::{decode, register};
use crate::{crafting::saved_stack, native, player_transactions, saved_data};

#[derive(Clone, PartialEq, Eq)]
enum Match {
    Single,
    FreshPair(String),
    Binding(String),
}

#[derive(Clone)]
pub struct Rule {
    owner: &'static str,
    item: String,
    kind: Match,
    key: u64,
    callback: abi::InventoryArchiveClickFn,
}

#[derive(Clone, Copy)]
struct BindingDomain {
    prefix: [i8; 4],
    payload_bytes: usize,
}

#[derive(Clone)]
pub struct PeerGrant {
    item: String,
    archive_owner: String,
    domain: BindingDomain,
}

#[derive(Clone, Copy)]
pub struct CommitObserver {
    owner: &'static str,
    key: u64,
    callback: abi::InventoryArchiveCommittedFn,
}

static RULES: native::HookList<Rule> = native::HookList::new();
static GRANTS: native::HookList<PeerGrant> = native::HookList::new();
static OBSERVERS: native::HookList<CommitObserver> = native::HookList::new();

pub static TABLE: abi::StackInteractionsV3 = table_v3(size_of::<abi::StackInteractionsV3>());
pub static BINDING_TABLE: abi::StackInteractionsV4 =
    table_v4(size_of::<abi::StackInteractionsV4>());
pub static OBSERVER_TABLE: abi::StackInteractionsV5 = abi::StackInteractionsV5 {
    v4: table_v4(size_of::<abi::StackInteractionsV5>()),
    on_archive_committed: stage_observer,
};

const fn table_v4(size: usize) -> abi::StackInteractionsV4 {
    abi::StackInteractionsV4 {
        v3: table_v3(size),
        allow_archive_binding: stage_grant,
        register_archive_binding: stage_binding,
    }
}

const fn table_v3(size: usize) -> abi::StackInteractionsV3 {
    abi::StackInteractionsV3 {
        v2: abi::StackInteractionsV2 {
            v1: abi::StackInteractionsV1 { size, register },
            register_archive: stage,
        },
        register_fresh_pair: stage_pair,
    }
}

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
        Match::Single,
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
    if cursor == slot || !crate::content::staged_owns_item(staging, slot) {
        return code::INVALID_DEFINITION;
    }
    add(
        staging,
        cursor,
        Match::FreshPair(slot.to_owned()),
        key,
        callback,
    )
}

unsafe extern "C" fn stage_grant(
    reg: Reg,
    peer: Str,
    archive_owner: Str,
    prefix: u32,
    payload_bytes: u32,
) -> i32 {
    // SAFETY: the registrar lends these exact ownership identifiers through registration.
    let (staging, peer, archive_owner) =
        unsafe { (native::staging(reg), peer.str(), archive_owner.str()) };
    let payload_bytes = payload_bytes as usize;
    if !(5..=abi::MAX_STACK_DATA).contains(&payload_bytes)
        || !crate::valid_mod_id(archive_owner)
        || !crate::content::staged_owns_item(staging, peer)
    {
        return code::INVALID_DEFINITION;
    }
    let grants = &mut staging.pre_actions.archive_binding_grants;
    if grants
        .iter()
        .any(|g| g.item == peer && g.archive_owner == archive_owner)
    {
        return code::DUPLICATE_ID;
    }
    grants.push(PeerGrant {
        item: peer.to_owned(),
        archive_owner: archive_owner.to_owned(),
        domain: BindingDomain {
            prefix: prefix.to_le_bytes().map(|byte| i8::from_ne_bytes([byte])),
            payload_bytes,
        },
    });
    code::OK
}

unsafe extern "C" fn stage_binding(
    reg: Reg,
    carrier: Str,
    peer: Str,
    key: u64,
    callback: abi::InventoryArchiveClickFn,
) -> i32 {
    // SAFETY: the registrar lends both exact logical item IDs through this call.
    let (staging, carrier, peer) = unsafe { (native::staging(reg), carrier.str(), peer.str()) };
    if carrier == peer || !crate::valid_resource_id(peer) {
        return code::INVALID_DEFINITION;
    }
    add(
        staging,
        carrier,
        Match::Binding(peer.to_owned()),
        key,
        callback,
    )
}

unsafe extern "C" fn stage_observer(
    reg: Reg,
    key: u64,
    callback: abi::InventoryArchiveCommittedFn,
) -> i32 {
    // SAFETY: the registrar is borrowed for the synchronous registration.
    let staging = unsafe { native::staging(reg) };
    let Some(owner) = crate::module(staging.mod_idx) else {
        return code::INVALID_DEFINITION;
    };
    if !staging
        .saved_keys
        .iter()
        .any(|(declared, _)| *declared == key)
    {
        return code::INVALID_DEFINITION;
    }
    let observers = &mut staging.pre_actions.archive_observers;
    if observers.iter().any(|observer| observer.key == key) {
        return code::DUPLICATE_ID;
    }
    observers.push(CommitObserver {
        owner: owner.id,
        key,
        callback,
    });
    code::OK
}

fn add(
    staging: &mut crate::Staging<'_>,
    item: &str,
    kind: Match,
    key: u64,
    callback: abi::InventoryArchiveClickFn,
) -> i32 {
    let Some(owner) = crate::module(staging.mod_idx) else {
        return code::INVALID_DEFINITION;
    };
    if !staging.saved_keys.iter().any(|(k, _)| *k == key)
        || !crate::content::staged_owns_item(staging, item)
    {
        return code::INVALID_DEFINITION;
    }
    let rules = &mut staging.pre_actions.archive_clicks;
    if rules.iter().any(|r| r.item == item && r.kind == kind) {
        return code::DUPLICATE_ID;
    }
    rules.push(Rule {
        owner: owner.id,
        item: item.to_owned(),
        kind,
        key,
        callback,
    });
    code::OK
}

pub fn commit(rules: &[Rule], grants: &[PeerGrant], observers: &[CommitObserver]) {
    for observer in observers {
        OBSERVERS.push(*observer);
    }
    for grant in grants {
        GRANTS.push(grant.clone());
    }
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
        rules.iter().any(|r| match &r.kind {
            Match::Single => cursor.item.has_id(&r.item) || slot.item.has_id(&r.item),
            Match::FreshPair(other) => cursor.item.has_id(&r.item) && slot.item.has_id(other),
            Match::Binding(peer) => binding_side(r, peer, cursor.into(), slot.into()).is_some(),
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
const BINDING_DATA: &str = "moddedmc:data";

fn has_binding_data(stack: &ItemStack) -> bool {
    stack
        .get_data_component::<CustomDataImpl>()
        .is_some_and(|v| v.data.child_tags.contains_key(BINDING_DATA))
}

fn newly_bound(before: &ItemStack, after: &ItemStack) -> bool {
    adds_binding(before, after, |_| true)
}

fn adds_binding(
    before: &ItemStack,
    after: &ItemStack,
    accepts_payload: impl FnOnce(&[i8]) -> bool,
) -> bool {
    if before.item_count != 1 || after.item_count != 1 || before.item.id != after.item.id {
        return false;
    }
    let mut custom = before
        .get_data_component::<CustomDataImpl>()
        .map_or_else(NbtCompound::new, |v| v.data.clone());
    if custom.child_tags.contains_key(BINDING_DATA) {
        return false;
    }
    let Some(raw) = after
        .get_data_component::<CustomDataImpl>()
        .and_then(|v| v.data.get_byte_array(BINDING_DATA))
    else {
        return false;
    };
    if raw.is_empty() || raw.len() > abi::MAX_STACK_DATA || !accepts_payload(raw) {
        return false;
    }
    custom.put(
        BINDING_DATA,
        NbtTag::ByteArray(raw.to_vec().into_boxed_slice()),
    );
    let mut expected = before.clone();
    expected.set_data_component(CustomDataImpl::new(custom));
    expected.are_equal(after)
}

#[derive(Clone, Copy)]
struct BindingInput {
    item: &'static pumpkin_data::item::Item,
    singleton: bool,
    fresh: bool,
}

impl From<&ItemStack> for BindingInput {
    fn from(stack: &ItemStack) -> Self {
        Self {
            item: stack.item,
            singleton: stack.item_count == 1,
            fresh: !has_binding_data(stack),
        }
    }
}

fn binding_side(rule: &Rule, peer: &str, cursor: BindingInput, slot: BindingInput) -> Option<bool> {
    if !cursor.singleton || !slot.singleton {
        return None;
    }
    if cursor.item.has_id(&rule.item) && slot.item.has_id(peer) && slot.fresh {
        Some(true)
    } else if slot.item.has_id(&rule.item) && cursor.item.has_id(peer) && cursor.fresh {
        Some(false)
    } else {
        None
    }
}

fn granted_binding(before: &ItemStack, after: &ItemStack, domain: BindingDomain) -> bool {
    adds_binding(before, after, |raw| {
        raw.len() == domain.payload_bytes && raw.starts_with(&domain.prefix)
    })
}

fn valid_binding(
    before: (&ItemStack, &ItemStack),
    after: (&ItemStack, &ItemStack),
    on_cursor: bool,
    domain: BindingDomain,
) -> bool {
    let (carrier, peer, carrier_after, peer_after) = if on_cursor {
        (before.0, before.1, after.0, after.1)
    } else {
        (before.1, before.0, after.1, after.0)
    };
    carrier.item_count == 1
        && carrier_after.item_count == 1
        && carrier.item.id == carrier_after.item.id
        && granted_binding(peer, peer_after, domain)
}

fn settle(
    player: &Player,
    mut press: SecondaryInventoryPress<'_, '_, '_>,
) -> SecondaryInventoryOutcome {
    let Ok(physical_slot) = u32::try_from(press.physical_slot) else {
        return SecondaryInventoryOutcome::Handled;
    };
    let Some(rules) = RULES.snapshot() else {
        return SecondaryInventoryOutcome::Pass;
    };
    let (Some(cursor), Some(slot)) = (saved_stack(press.cursor), saved_stack(press.clicked)) else {
        return SecondaryInventoryOutcome::Handled;
    };
    let (cursor_item, slot_item) = (press.cursor.item, press.clicked.item);
    let pair = rules.iter().filter_map(|r| {
        matches!(&r.kind, Match::FreshPair(id) if cursor_item.has_id(&r.item) && slot_item.has_id(id))
            .then_some((r, true, None))
    });
    let (cursor_binding, slot_binding) = (
        BindingInput::from(&*press.cursor),
        BindingInput::from(press.clicked),
    );
    let bindings = rules.iter().filter_map(|r| {
        let Match::Binding(peer) = &r.kind else {
            return None;
        };
        let on_cursor = binding_side(r, peer, cursor_binding, slot_binding)?;
        let grants = GRANTS.snapshot()?;
        let grant = grants
            .iter()
            .find(|g| g.item == *peer && g.archive_owner == r.owner)?;
        Some((r, on_cursor, Some(grant.domain)))
    });
    let singles = [(press.cursor.item, true), (press.clicked.item, false)]
        .into_iter()
        .flat_map(|(item, on_cursor)| {
            rules
                .iter()
                .filter(move |r| matches!(r.kind, Match::Single) && item.has_id(&r.item))
                .map(move |r| (r, on_cursor, None))
        });
    for (rule, on_cursor, domain) in pair.chain(bindings).chain(singles) {
        let world = player.world();
        let Some((key, prior)) = saved_data::owned_archive_image(&world, rule.owner, rule.key)
        else {
            return SecondaryInventoryOutcome::Handled;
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
                && match (&rule.kind, domain) {
                    (Match::FreshPair(_), _) => {
                        newly_bound(press.cursor, &c.cursor) && newly_bound(press.clicked, &c.slot)
                    }
                    (Match::Binding(_), Some(domain)) => valid_binding(
                        (press.cursor, press.clicked),
                        (&c.cursor, &c.slot),
                        on_cursor,
                        domain,
                    ),
                    (Match::Single, _) if on_cursor => paid_remainder(press.clicked, &c.slot),
                    (Match::Single, _) => paid_remainder(press.cursor, &c.cursor),
                    _ => false,
                }
                && prior.as_ref() != Some(&c.archive)
                && !(press.cursor.are_equal(&c.cursor) && press.clicked.are_equal(&c.slot))
        }) else {
            return SecondaryInventoryOutcome::Handled;
        };
        return finish(
            world,
            player,
            &mut press,
            rule,
            on_cursor,
            player_transactions::ArchivePair {
                key,
                before: prior,
                after: change.archive,
                cursor: change.cursor,
                slot: change.slot,
            },
        );
    }
    SecondaryInventoryOutcome::Pass
}

fn finish(
    world: Arc<World>,
    player: &Player,
    press: &mut SecondaryInventoryPress<'_, '_, '_>,
    rule: &Rule,
    on_cursor: bool,
    pair: player_transactions::ArchivePair,
) -> SecondaryInventoryOutcome {
    let callback = if matches!(rule.kind, Match::Single) {
        OBSERVERS.snapshot().and_then(|observers| {
            observers
                .iter()
                .find(|observer| observer.key == rule.key && observer.owner == rule.owner)
                .map(|observer| observer.callback)
        })
    } else {
        None
    };
    let notification = if let Some(callback) = callback {
        let (before, after) = if on_cursor {
            (&*press.cursor, &pair.cursor)
        } else {
            (press.clicked, &pair.slot)
        };
        let (Some(before), Some(after)) = (saved_stack(before), saved_stack(after)) else {
            return SecondaryInventoryOutcome::Handled;
        };
        Some((callback, before, after))
    } else {
        None
    };
    let committed = player_transactions::settle_secondary_pair(&world, player, press, pair);

    // A refused comparison consumes the admitted gesture without emitting a notification.
    // An unobserved commit needs no allocation or deferred work.
    if let (true, Some((notify, before, after))) = (committed, notification) {
        let key = rule.key;
        return SecondaryInventoryOutcome::Committed(Box::new(move |player| {
            let actor: &dyn EntityBase = player;
            // SAFETY: this native effect runs after all source guards; both handles and the
            // canonical copies live until the synchronous observer returns.
            unsafe {
                notify(
                    ptr::from_ref(world.as_ref()).cast(),
                    ptr::from_ref(&actor).cast(),
                    key,
                    Str::new(&before),
                    Str::new(&after),
                );
            }
        }));
    }
    SecondaryInventoryOutcome::Handled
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
    fn owner_grant_changes_only_the_blank_peers_exact_payload() {
        let domain = BindingDomain {
            prefix: [83, 83, 66, 49],
            payload_bytes: 6,
        };
        let mut carrier = ItemStack::new(1, &Item::PAPER);
        carrier.set_custom_name("held carrier".into());
        let mut canonical = carrier.clone();
        canonical.set_custom_name("same identity, rewritten body".into());
        let mut peer = ItemStack::new(1, &Item::STICK);
        peer.set_custom_name("peer name stays".into());
        let bind = |bytes: &[i8]| {
            let mut result = peer.clone();
            let mut data = NbtCompound::new();
            data.put(
                BINDING_DATA,
                NbtTag::ByteArray(bytes.to_vec().into_boxed_slice()),
            );
            result.set_data_component(CustomDataImpl::new(data));
            result
        };
        let bound = bind(&[83, 83, 66, 49, 0, 1]);
        assert!(valid_binding(
            (&carrier, &peer),
            (&canonical, &bound),
            true,
            domain
        ));
        assert!(valid_binding(
            (&peer, &carrier),
            (&bound, &canonical),
            false,
            domain
        ));
        assert!(valid_binding(
            (&carrier, &peer),
            (&carrier, &bound),
            true,
            domain
        ));
        assert!(!valid_binding(
            (&carrier, &bound),
            (&canonical, &bound),
            true,
            domain
        ));
        assert!(!granted_binding(&peer, &bind(&[83, 83, 66, 49, 1]), domain));
        assert!(!granted_binding(
            &peer,
            &bind(&[83, 83, 84, 49, 0, 1]),
            domain
        ));
        let mut wrong_name = bound.clone();
        wrong_name.set_custom_name("replaced".into());
        assert!(!granted_binding(&peer, &wrong_name, domain));
        canonical.item_count = 2;
        assert!(!valid_binding(
            (&carrier, &peer),
            (&canonical, &bound),
            true,
            domain
        ));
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
