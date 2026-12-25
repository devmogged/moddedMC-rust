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
    SplitBinding(String),
    Split(String),
}

#[derive(Clone, Copy)]
enum Proposal {
    Archive(abi::InventoryArchiveClickFn),
    WorldArchive(abi::WorldInventoryArchiveClickFn),
    Split(abi::InventoryArchiveSplitClickFn),
}

#[derive(Clone)]
pub struct Rule {
    owner: &'static str,
    item: String,
    kind: Match,
    key: u64,
    callback: Proposal,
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
static FEEDBACK: native::HookList<FeedbackObserver> = native::HookList::new();

#[derive(Clone)]
pub struct FeedbackObserver {
    owner: &'static str,
    key: u64,
    peer: String,
    callback: abi::InventoryArchiveFeedbackFn,
}

pub static TABLE: abi::StackInteractionsV3 = table_v3(size_of::<abi::StackInteractionsV3>());
pub static BINDING_TABLE: abi::StackInteractionsV4 =
    table_v4(size_of::<abi::StackInteractionsV4>());
pub static OBSERVER_TABLE: abi::StackInteractionsV5 =
    table_v5(size_of::<abi::StackInteractionsV5>());
pub static SPLIT_TABLE: abi::StackInteractionsV6 = table_v6(size_of::<abi::StackInteractionsV6>());
pub static WORLD_TABLE: abi::StackInteractionsV7 = table_v7(size_of::<abi::StackInteractionsV7>());
pub static SPLIT_BINDING_TABLE: abi::StackInteractionsV8 =
    table_v8(size_of::<abi::StackInteractionsV8>());
pub static FEEDBACK_TABLE: abi::StackInteractionsV9 = abi::StackInteractionsV9 {
    v8: table_v8(size_of::<abi::StackInteractionsV9>()),
    allow_additional_archive_binding: stage_additional_grant,
    on_archive_feedback: stage_feedback,
};

const fn table_v8(size: usize) -> abi::StackInteractionsV8 {
    abi::StackInteractionsV8 {
        v7: table_v7(size),
        register_archive_split_binding: stage_split_binding,
    }
}

const fn table_v7(size: usize) -> abi::StackInteractionsV7 {
    abi::StackInteractionsV7 {
        v6: table_v6(size),
        register_world: super::register_world,
        register_world_archive: stage_world_archive,
    }
}

const fn table_v6(size: usize) -> abi::StackInteractionsV6 {
    abi::StackInteractionsV6 {
        v5: table_v5(size),
        register_archive_split: stage_split,
    }
}

const fn table_v5(size: usize) -> abi::StackInteractionsV5 {
    abi::StackInteractionsV5 {
        v4: table_v4(size),
        on_archive_committed: stage_observer,
    }
}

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
        Proposal::Archive(callback),
    )
}

unsafe extern "C" fn stage_world_archive(
    reg: Reg,
    item: Str,
    key: u64,
    callback: abi::WorldInventoryArchiveClickFn,
) -> i32 {
    // SAFETY: this exact same-scope registrar and item are lent through registration.
    let (staging, item) = unsafe { (native::staging(reg), item.str()) };
    add(
        staging,
        item,
        Match::Single,
        key,
        Proposal::WorldArchive(callback),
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
        Proposal::Archive(callback),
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
    let (staging, peer, owner) = unsafe { (native::staging(reg), peer.str(), archive_owner.str()) };
    add_grant(staging, peer, owner, prefix, payload_bytes, false)
}

unsafe extern "C" fn stage_additional_grant(
    reg: Reg,
    peer: Str,
    archive_owner: Str,
    prefix: u32,
    payload_bytes: u32,
) -> i32 {
    // SAFETY: the registrar lends these exact ownership identifiers through registration.
    let (staging, peer, owner) = unsafe { (native::staging(reg), peer.str(), archive_owner.str()) };
    add_grant(staging, peer, owner, prefix, payload_bytes, true)
}

fn add_grant(
    staging: &mut crate::Staging<'_>,
    peer: &str,
    archive_owner: &str,
    prefix: u32,
    payload_bytes: u32,
    additional: bool,
) -> i32 {
    let payload_bytes = payload_bytes as usize;
    if !(5..=abi::MAX_STACK_DATA).contains(&payload_bytes)
        || !crate::valid_mod_id(archive_owner)
        || !crate::content::staged_owns_item(staging, peer)
    {
        return code::INVALID_DEFINITION;
    }
    let domain = BindingDomain {
        prefix: prefix.to_le_bytes().map(|byte| i8::from_ne_bytes([byte])),
        payload_bytes,
    };
    let grants = &mut staging.pre_actions.archive_binding_grants;
    let for_peer = || {
        grants
            .iter()
            .filter(|g| g.item == peer && g.archive_owner == archive_owner)
    };
    if additional && for_peer().next().is_none() {
        return code::INVALID_DEFINITION;
    }
    // Alternative domains must be distinct, not a widened length on the same prefix.
    if for_peer().any(|g| !additional || g.domain.prefix == domain.prefix) {
        return code::DUPLICATE_ID;
    }
    grants.push(PeerGrant {
        item: peer.to_owned(),
        archive_owner: archive_owner.to_owned(),
        domain,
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
        Proposal::Archive(callback),
    )
}

unsafe extern "C" fn stage_split_binding(
    reg: Reg,
    carrier: Str,
    peer: Str,
    key: u64,
    callback: abi::InventoryArchiveClickFn,
) -> i32 {
    // SAFETY: exact item identifiers and their owner are lent for registration.
    let (staging, carrier, peer) = unsafe { (native::staging(reg), carrier.str(), peer.str()) };
    if carrier == peer || !crate::valid_resource_id(peer) {
        return code::INVALID_DEFINITION;
    }
    add(
        staging,
        carrier,
        Match::SplitBinding(peer.to_owned()),
        key,
        Proposal::Archive(callback),
    )
}

unsafe extern "C" fn stage_split(
    reg: Reg,
    item: Str,
    paid: Str,
    key: u64,
    callback: abi::InventoryArchiveSplitClickFn,
) -> i32 {
    // SAFETY: the exact staged identifiers live through synchronous registration.
    let (staging, item, paid) = unsafe { (native::staging(reg), item.str(), paid.str()) };
    if item == paid || !crate::valid_resource_id(paid) {
        return code::INVALID_DEFINITION;
    }
    add(
        staging,
        item,
        Match::Split(paid.to_owned()),
        key,
        Proposal::Split(callback),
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

unsafe extern "C" fn stage_feedback(
    reg: Reg,
    key: u64,
    peer: Str,
    callback: abi::InventoryArchiveFeedbackFn,
) -> i32 {
    // SAFETY: the registrar and the exact opposing ID are lent for registration.
    let (staging, peer) = unsafe { (native::staging(reg), peer.str()) };
    let Some(owner) = crate::module(staging.mod_idx) else {
        return code::INVALID_DEFINITION;
    };
    if !crate::valid_resource_id(peer)
        || !staging
            .saved_keys
            .iter()
            .any(|(declared, _)| *declared == key)
    {
        return code::INVALID_DEFINITION;
    }
    let feedback = &mut staging.pre_actions.archive_feedback;
    if feedback.iter().any(|effect| effect.key == key) {
        return code::DUPLICATE_ID;
    }
    feedback.push(FeedbackObserver {
        owner: owner.id,
        key,
        peer: peer.to_owned(),
        callback,
    });
    code::OK
}

fn add(
    staging: &mut crate::Staging<'_>,
    item: &str,
    kind: Match,
    key: u64,
    callback: Proposal,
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

pub fn commit(
    rules: &[Rule],
    grants: &[PeerGrant],
    observers: &[CommitObserver],
    feedback: &[FeedbackObserver],
) {
    for effect in feedback {
        FEEDBACK.push(effect.clone());
    }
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
            Match::Binding(peer) | Match::SplitBinding(peer) => {
                binding_side(r, peer, cursor.into(), slot.into()).is_some()
            }
            Match::Split(paid) => split_side(r, paid, cursor.into(), slot.into()).is_some(),
        })
    })
}

struct Change {
    cursor: ItemStack,
    slot: ItemStack,
    archive: Vec<u8>,
    output: Option<ItemStack>,
}

unsafe extern "C" fn emit(
    ctx: *mut std::ffi::c_void,
    cursor: Str,
    slot: Str,
    archive: Str,
) -> bool {
    // SAFETY: settle lends this result to one synchronous proposal.
    let out = unsafe { &mut *ctx.cast::<Option<Change>>() };
    if out.is_some() {
        return false;
    }
    *out = read_change(cursor, slot, archive, None);
    out.is_some()
}

unsafe extern "C" fn emit_split(
    ctx: *mut std::ffi::c_void,
    cursor: Str,
    slot: Str,
    archive: Str,
    output: Str,
) -> bool {
    // SAFETY: settle lends this result to one synchronous proposal.
    let out = unsafe { &mut *ctx.cast::<Option<Change>>() };
    if out.is_some() {
        return false;
    }
    *out = read_change(cursor, slot, archive, Some(output));
    out.is_some()
}

fn read_change(cursor: Str, slot: Str, archive: Str, output: Option<Str>) -> Option<Change> {
    let valid = |s: Str, limit| s.len <= limit && (s.len == 0 || !s.ptr.is_null());
    if !valid(archive, abi::MAX_SAVED_DATA_BYTES)
        || ![cursor, slot]
            .into_iter()
            .all(|s| valid(s, abi::MAX_STACK_BYTES))
    {
        return None;
    }
    let output = match output {
        Some(s) => {
            if !valid(s, abi::MAX_STACK_BYTES) || s.len == 0 {
                return None;
            }
            let decoded = decode(s)?;
            if decoded.is_empty() || decoded.item_count != 1 {
                return None;
            }
            Some(decoded)
        }
        None => None,
    };
    // SAFETY: the bounded, non-null archive is copied inside the synchronous proposal.
    let archive = unsafe { archive.bytes() }.to_vec();
    Some(Change {
        cursor: decode(cursor)?,
        slot: decode(slot)?,
        archive,
        output,
    })
}

const fn retained(before: &ItemStack, after: &ItemStack) -> bool {
    after.is_empty() || (before.item.id == after.item.id && after.item_count <= before.item_count)
}

// Only the registered item can rewrite its own components. A partial payment must
// leave the exact original variant on the other physical participant.
fn paid_remainder(before: &ItemStack, after: &ItemStack) -> bool {
    after.is_empty() || before.are_items_and_components_equal(after)
}

fn spent_one_exact(before: &ItemStack, after: &ItemStack) -> bool {
    match before.item_count.checked_sub(1) {
        Some(0) => after.is_empty(),
        Some(remaining) => {
            after.item_count == remaining && before.are_items_and_components_equal(after)
        }
        None => false,
    }
}

fn split_side(rule: &Rule, paid: &str, cursor: BindingInput, slot: BindingInput) -> Option<bool> {
    if cursor.count > 1 && cursor.item.has_id(&rule.item) && slot.item.has_id(paid) {
        Some(true)
    } else if slot.count > 1 && slot.item.has_id(&rule.item) && cursor.item.has_id(paid) {
        Some(false)
    } else {
        None
    }
}

fn valid_split(
    before: (&ItemStack, &ItemStack),
    after: (&ItemStack, &ItemStack),
    on_cursor: bool,
    output: &ItemStack,
) -> bool {
    let owned = if on_cursor { before.0 } else { before.1 };
    owned.item_count > 1
        && output.item.id == owned.item.id
        && output.item_count == 1
        && spent_one_exact(before.0, after.0)
        && spent_one_exact(before.1, after.1)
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
    count: u8,
    fresh: bool,
}

impl From<&ItemStack> for BindingInput {
    fn from(stack: &ItemStack) -> Self {
        Self {
            item: stack.item,
            count: stack.item_count,
            fresh: !has_binding_data(stack),
        }
    }
}

fn binding_side(rule: &Rule, peer: &str, cursor: BindingInput, slot: BindingInput) -> Option<bool> {
    let split = matches!(rule.kind, Match::SplitBinding(_));
    if cursor.count == 0 || slot.count == 0 || split == (cursor.count == 1 && slot.count == 1) {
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

#[derive(Clone, Copy)]
struct ProposalInput<'a> {
    world: abi::WorldRef,
    actor: &'a [u8],
    physical_slot: u32,
    cursor: &'a [u8],
    slot: &'a [u8],
    on_cursor: bool,
    archive: Option<&'a [u8]>,
}

fn propose(callback: Proposal, input: ProposalInput<'_>) -> (u8, Option<Change>) {
    let mut change = None;
    let actor = Str::new(input.actor);
    let cursor = Str::new(input.cursor);
    let slot = Str::new(input.slot);
    let archive = Str::new(input.archive.unwrap_or_default());
    let target = (&raw mut change).cast();
    // SAFETY: the canonical input borrows and receiver only live through this pure proposal.
    let status = unsafe {
        match callback {
            Proposal::Archive(call) => call(
                actor,
                input.physical_slot,
                cursor,
                slot,
                input.on_cursor,
                input.archive.is_some(),
                archive,
                target,
                emit,
            ),
            Proposal::WorldArchive(call) => call(
                input.world,
                actor,
                input.physical_slot,
                cursor,
                slot,
                input.on_cursor,
                input.archive.is_some(),
                archive,
                target,
                emit,
            ),
            Proposal::Split(call) => call(
                actor,
                input.physical_slot,
                cursor,
                slot,
                input.on_cursor,
                input.archive.is_some(),
                archive,
                target,
                emit_split,
            ),
        }
    };
    (status, change)
}

fn valid_change(
    rule: &Rule,
    binding: Option<BindingDomain>,
    before: (&ItemStack, &ItemStack),
    change: &Change,
    on_cursor: bool,
) -> bool {
    let after = (&change.cursor, &change.slot);
    retained(before.0, after.0)
        && retained(before.1, after.1)
        && match (&rule.kind, binding) {
            (Match::FreshPair(_), _) => {
                newly_bound(before.0, after.0) && newly_bound(before.1, after.1)
            }
            (Match::Binding(_), Some(domain)) => valid_binding(before, after, on_cursor, domain),
            (Match::SplitBinding(_), Some(domain)) => {
                change.output.is_none()
                    && valid_binding(
                        (&before.0.copy_with_count(1), &before.1.copy_with_count(1)),
                        after,
                        on_cursor,
                        domain,
                    )
            }
            (Match::Split(_), _) => change
                .output
                .as_ref()
                .is_some_and(|out| valid_split(before, after, on_cursor, out)),
            (Match::Single, _) if on_cursor => paid_remainder(before.1, after.1),
            (Match::Single, _) => paid_remainder(before.0, after.0),
            _ => false,
        }
        && !(before.0.are_equal(after.0) && before.1.are_equal(after.1))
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
    let cursor_input = BindingInput::from(&*press.cursor);
    let slot_input = BindingInput::from(press.clicked);
    let grants = GRANTS.snapshot();
    for (rule, on_cursor, peer) in
        matching_rules(&rules, grants.as_deref(), cursor_input, slot_input)
    {
        let world = player.world();
        let Some((key, prior)) = saved_data::owned_archive_image(&world, rule.owner, rule.key)
        else {
            return SecondaryInventoryOutcome::Handled;
        };
        let (decision, result) = propose(
            rule.callback,
            ProposalInput {
                world: Arc::as_ptr(&world).cast(),
                actor: player.gameprofile.id.as_bytes(),
                physical_slot,
                cursor: &cursor,
                slot: &slot,
                on_cursor,
                archive: prior.as_deref(),
            },
        );
        if decision == 0 && result.is_none() {
            continue;
        }
        let other = if on_cursor {
            slot_input.item
        } else {
            cursor_input.item
        };
        let feedback = feedback_for(rule, |peer| other.has_id(peer));
        if decision == abi::INVENTORY_ARCHIVE_REFUSAL
            && result.is_none()
            && let Some(observer) = feedback
        {
            let effect = PendingFeedback::new(
                observer,
                [cursor, slot],
                (on_cursor, physical_slot),
                prior,
                false,
            );
            return SecondaryInventoryOutcome::HandledWithEffect(Box::new(move |player| {
                effect.deliver(&world, player);
            }));
        }
        let Some(change) = result.filter(|change| {
            decision == 2
                && prior.as_ref() != Some(&change.archive)
                && valid_granted_change(
                    rule,
                    (&*press.cursor, press.clicked),
                    change,
                    on_cursor,
                    peer.zip(grants.as_deref()),
                )
        }) else {
            return SecondaryInventoryOutcome::Handled;
        };
        let feedback = feedback.map(|observer| {
            PendingFeedback::new(
                observer,
                [cursor, slot],
                (on_cursor, physical_slot),
                prior.clone(),
                true,
            )
        });
        let (archive, cursor, slot, outputs) =
            plan_delivery(change, (&*press.cursor, press.clicked), rule, on_cursor);
        return finish(
            world,
            player,
            &mut press,
            rule,
            on_cursor,
            player_transactions::ArchivePair {
                key,
                before: prior,
                after: archive,
                cursor,
                slot,
                outputs,
            },
            feedback,
        );
    }
    SecondaryInventoryOutcome::Pass
}

fn matching_rules<'a>(
    rules: &'a [Rule],
    grants: Option<&'a [PeerGrant]>,
    cursor_binding: BindingInput,
    slot_binding: BindingInput,
) -> impl Iterator<Item = (&'a Rule, bool, Option<&'a str>)> {
    let (cursor_item, slot_item) = (cursor_binding.item, slot_binding.item);
    let pair = rules.iter().filter_map(move |r| {
        matches!(&r.kind, Match::FreshPair(id) if cursor_item.has_id(&r.item) && slot_item.has_id(id))
            .then_some((r, true, None))
    });
    let bindings = rules.iter().filter_map(move |r| {
        let (Match::Binding(peer) | Match::SplitBinding(peer)) = &r.kind else {
            return None;
        };
        let on_cursor = binding_side(r, peer, cursor_binding, slot_binding)?;
        grants?
            .iter()
            .any(|g| g.item == *peer && g.archive_owner == r.owner)
            .then_some((r, on_cursor, Some(peer.as_str())))
    });
    let splits = rules.iter().filter_map(move |r| {
        let Match::Split(paid) = &r.kind else {
            return None;
        };
        Some((r, split_side(r, paid, cursor_binding, slot_binding)?, None))
    });
    let singles = [(cursor_item, true), (slot_item, false)]
        .into_iter()
        .flat_map(move |(item, on_cursor)| {
            rules
                .iter()
                .filter(move |r| matches!(r.kind, Match::Single) && item.has_id(&r.item))
                .map(move |r| (r, on_cursor, None))
        });
    pair.chain(bindings).chain(splits).chain(singles)
}

fn valid_granted_change(
    rule: &Rule,
    before: (&ItemStack, &ItemStack),
    change: &Change,
    on_cursor: bool,
    peer: Option<(&str, &[PeerGrant])>,
) -> bool {
    if let Some((peer, grants)) = peer {
        grants
            .iter()
            .filter(|g| g.item == peer && g.archive_owner == rule.owner)
            .any(|g| valid_change(rule, Some(g.domain), before, change, on_cursor))
    } else {
        valid_change(rule, None, before, change, on_cursor)
    }
}

type Delivery = (Vec<u8>, ItemStack, ItemStack, [Option<ItemStack>; 2]);

fn plan_delivery(
    change: Change,
    before: (&ItemStack, &ItemStack),
    rule: &Rule,
    on_cursor: bool,
) -> Delivery {
    if !matches!(rule.kind, Match::SplitBinding(_)) {
        return (
            change.archive,
            change.cursor,
            change.slot,
            [change.output, None],
        );
    }
    let (cursor, cursor_output) = split_binding_unit(before.0, change.cursor);
    let (slot, slot_output) = split_binding_unit(before.1, change.slot);
    // The released gesture offers a split charged peer before the split
    // linked endpoint, even when their click order is reversed.
    let outputs = if on_cursor {
        [slot_output, cursor_output]
    } else {
        [cursor_output, slot_output]
    };
    (change.archive, cursor, slot, outputs)
}

fn split_binding_unit(before: &ItemStack, bound: ItemStack) -> (ItemStack, Option<ItemStack>) {
    if before.item_count == 1 {
        (bound, None)
    } else {
        // Validation has already admitted a nonempty input and one bound unit.
        (before.copy_with_count(before.item_count - 1), Some(bound))
    }
}

fn finish(
    world: Arc<World>,
    player: &Player,
    press: &mut SecondaryInventoryPress<'_, '_, '_>,
    rule: &Rule,
    on_cursor: bool,
    pair: player_transactions::ArchivePair,
    feedback: Option<PendingFeedback>,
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
    let Some(completed) = player_transactions::settle_secondary_pair(&world, player, press, pair)
    else {
        return SecondaryInventoryOutcome::Handled;
    };
    if notification.is_none() && feedback.is_none() && completed.delivery_equipment_slots.is_empty()
    {
        return SecondaryInventoryOutcome::Handled;
    }
    let key = rule.key;
    SecondaryInventoryOutcome::Committed(Box::new(move |player| {
        for slot in completed.delivery_equipment_slots.iter().copied() {
            player_transactions::sync_delivered_equipment(player, slot);
        }
        if let Some(effect) = feedback {
            effect.deliver(&world, player);
        }
        if let Some((notify, before, after)) = notification {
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
        }
    }))
}

fn feedback_for(rule: &Rule, is_peer: impl Fn(&str) -> bool) -> Option<FeedbackObserver> {
    FEEDBACK
        .snapshot()?
        .iter()
        .find(|effect| {
            effect.key == rule.key && effect.owner == rule.owner && is_peer(&effect.peer)
        })
        .cloned()
}

struct PendingFeedback {
    observer: FeedbackObserver,
    pair: [Vec<u8>; 2],
    on_cursor: bool,
    physical_slot: u32,
    prior: Option<Vec<u8>>,
    paid: bool,
}

impl PendingFeedback {
    const fn new(
        observer: FeedbackObserver,
        pair: [Vec<u8>; 2],
        (on_cursor, physical_slot): (bool, u32),
        prior: Option<Vec<u8>>,
        paid: bool,
    ) -> Self {
        Self {
            observer,
            pair,
            on_cursor,
            physical_slot,
            prior,
            paid,
        }
    }

    fn deliver(self, world: &World, player: &Player) {
        let actor: &dyn EntityBase = player;
        let event = abi::InventoryArchiveFeedback {
            world: ptr::from_ref(world).cast(),
            player: ptr::from_ref(&actor).cast(),
            key: self.observer.key,
            actor_id: Str::new(player.gameprofile.id.as_bytes()),
            physical_slot: self.physical_slot,
            cursor_before: Str::new(&self.pair[0]),
            slot_before: Str::new(&self.pair[1]),
            registered_on_cursor: self.on_cursor,
            paid: self.paid,
            archive_present: self.prior.is_some(),
            archive_before: Str::new(self.prior.as_deref().unwrap_or_default()),
        };
        // SAFETY: this opt-in owner effect borrows the checked actor and captured images
        // only after the native inventory and snapshot guards were released.
        unsafe { (self.observer.callback)(&raw const event) };
    }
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

    #[test]
    fn paid_split_keeps_both_remainders_and_only_returns_one_owned_type() {
        let mut original = ItemStack::new(3, &Item::BARREL);
        original.set_custom_name("Original endpoint".into());
        let mut paid = ItemStack::new(2, &Item::PAPER);
        paid.set_custom_name("Paid permit".into());
        let remainder = original.copy_with_count(2);
        let used = paid.copy_with_count(1);
        let mut joined = original.copy_with_count(1);
        joined.set_custom_name("Linked endpoint".into());
        assert!(valid_split(
            (&original, &paid),
            (&remainder, &used),
            true,
            &joined
        ));
        assert!(valid_split(
            (&paid, &original),
            (&used, &remainder),
            false,
            &joined
        ));
        assert!(!valid_split(
            (&original, &paid),
            (&remainder, &paid),
            true,
            &joined
        ));
        assert!(!valid_split(
            (&original, &paid),
            (&remainder, ItemStack::EMPTY),
            true,
            &joined
        ));
        assert!(!valid_split(
            (&original, &paid),
            (&joined, &used),
            true,
            &joined
        ));
        assert!(!valid_split(
            (&original, &paid),
            (&remainder, &used),
            true,
            &paid.copy_with_count(1)
        ));
        assert!(!valid_split(
            (&original, &paid),
            (&remainder, &used),
            true,
            &joined.copy_with_count(2)
        ));
        let mut rewritten = used;
        rewritten.set_custom_name("Different permit".into());
        assert!(!valid_split(
            (&original, &paid),
            (&remainder, &rewritten),
            true,
            &joined
        ));
        assert!(spent_one_exact(&paid.copy_with_count(1), ItemStack::EMPTY));
    }
}
