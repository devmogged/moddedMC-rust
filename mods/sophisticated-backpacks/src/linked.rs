//! The backpack store is the canonical linked-storage backend. Membership and
//! linker mutations in this module are confined to that single saved record.
//! Physical stack/block transitions need the host durable-transfer journal.
use super::*;
use moddedmc_api::stack_interactions::{
    ArchiveDecision, ArchiveInteraction, ArchivePress, ArchiveSplitBindingDecision,
    SplitArchiveBinding,
};
use std::collections::BTreeSet;

pub const LINKER: &str = "sophisticatedcore:ender_linker";
pub(super) const KEY_DOMAIN: [u8; 4] = *b"BKB1";
pub const LINK: u64 = 80;
pub const UNLINK: u64 = 81;
pub const CLEAR: u64 = 82;

pub fn control_icon(id: &str, name: &str) -> Stack {
    fastnbt::to_bytes(&HashMap::from([
        ("id", Value::String(id.into())),
        ("count", Value::Int(1)),
        (
            "components",
            Value::Compound(HashMap::from([(
                "minecraft:custom_name".into(),
                Value::String(name.into()),
            )])),
        ),
    ]))
    .ok()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Group {
    owner: [u8; 16],
    primary: u64,
    endpoints: BTreeSet<u64>,
    generation: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct View {
    pub group: u64,
    pub canonical: u64,
    pub generation: u64,
    pub carrier_tier: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Linker {
    Blank,
    Target(u64),
    PlacedStorage,
    PlacedTank,
}

pub(super) fn target(raw: &[u8]) -> Option<u64> {
    match linker(raw)? {
        Linker::Target(id) => Some(id),
        Linker::Blank | Linker::PlacedStorage | Linker::PlacedTank => None,
    }
}

fn is_bound(raw: &[u8]) -> bool {
    matches!(
        linker(raw),
        Some(Linker::Target(_) | Linker::PlacedStorage | Linker::PlacedTank)
    )
}

const LINKER_MAX_COUNT: u32 = 64;
pub(super) const CLEAR_RECIPE: &str = "sophisticatedcore:ender_linker_clear";

pub(super) fn clear_craft(recipe: &crafting::NativeRecipe<'_>) -> Option<crafting::Finished> {
    if recipe.recipe != CLEAR_RECIPE || recipe.serializer != CLEAR_RECIPE {
        return None;
    }
    let mut inputs = recipe.grid.iter().copied().filter(|raw| !raw.is_empty());
    let (_, linker) = held_single(inputs.next()?)?;
    if inputs.next().is_some() || !is_bound(&linker) {
        return None;
    }
    Some(crafting::Finished {
        result: set_target(&linker, None)?,
        remainders: Vec::new(),
    })
}

const ENDPOINT_RECIPE: &str = "sophisticatedcore:ender_linker_endpoint";

pub(super) fn register_paid_craft(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let sdk = crafting::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    if sdk.require_paid_recipe().is_err() {
        return Ok(());
    }
    let key = *KEY.get().ok_or(RegistrationError::InvalidDefinition)?;
    let ids = TIERS.map(|(id, ..)| format!("{NS}{id}"));
    let routes = ids.each_ref().map(|id| (ENDPOINT_RECIPE, id.as_str(), key));
    sdk.register_paid_recipes(registry, &routes, craft_preview, craft_take)
}

fn craft_inputs<'a>(grid: &[&'a [u8]]) -> Option<(usize, Vec<u8>, Linker, &'a [u8])> {
    let [(ai, a), (bi, b)] = crafting::exact_pair(grid)?;
    let (carrier_slot, raw_key, bag) = if held_single(a)
        .is_some_and(|(_, unit)| single_item_id(&unit).as_deref() == Some(LINKER))
    {
        (bi, a, b)
    } else {
        (ai, b, a)
    };
    let (_, key) = held_single(raw_key)?;
    let kind = linker(&key)?;
    if matches!(kind, Linker::PlacedStorage | Linker::PlacedTank)
        || !mob_backpacks::plain_for_stash(bag)
    {
        return None;
    }
    carrier(bag)?;
    Some((carrier_slot, key, kind, bag))
}

fn craft_preview(input: &crafting::NativeRecipe<'_>) -> Option<crafting::Finished> {
    let (_, key, kind, bag) = craft_inputs(&input.grid)?;
    Some(crafting::Finished {
        result: if kind == Linker::Blank {
            linker_presentation::pending(key)
        } else {
            bag.to_vec()
        },
        remainders: Vec::new(),
    })
}

fn craft_take(input: &crafting::PaidCrafting<'_>) -> Option<crafting::PaidCraftingResult> {
    let (slot, key, kind, bag) = craft_inputs(&input.grid)?;
    let mut store = opened_archive(input.archive)?;
    let (id, bound) = paid_carrier(&mut store, bag)?;
    let paid = store.enroll(id, input.player, &key, None).ok()?;
    store.transfer_revision = store.transfer_revision.checked_add(1)?;
    let finished = match kind {
        Linker::Blank => {
            let delivered = paid?;
            let result = match store.group_view(id, 0) {
                Some(view) if view.canonical == id => {
                    let name = linker_presentation::carrier_custom_name(&stack_fields(bag)?);
                    if let Some(name) = name {
                        linker_presentation::named_target(delivered, Some(&name))
                    } else {
                        delivered
                    }
                }
                _ => delivered,
            };
            crafting::Finished {
                result,
                remainders: vec![(slot, bound)],
            }
        }
        Linker::Target(_) if paid.is_none() => crafting::Finished {
            result: bound,
            remainders: Vec::new(),
        },
        _ => return None,
    };
    Some(crafting::PaidCraftingResult {
        finished,
        archive: store.encode()?,
    })
}

fn held_single(raw: &[u8]) -> Option<(u32, Vec<u8>)> {
    let count = transfers::amount(raw)?;
    (1..=LINKER_MAX_COUNT)
        .contains(&count)
        .then(|| transfers::counted(raw, 1))
        .flatten()
        .map(|single| (count, single))
}

pub(super) fn held_target(raw: &[u8]) -> Option<u64> {
    let (_, single) = held_single(raw)?;
    target(&single)
}

fn participants<'a>(press: &ArchivePress<'a>) -> (&'a [u8], &'a [u8]) {
    if press.registered_on_cursor {
        (press.cursor, press.slot)
    } else {
        (press.slot, press.cursor)
    }
}

fn opened_archive(raw: Option<&[u8]>) -> Option<Store> {
    raw.map_or_else(|| Some(Store::default()), Store::decode)
}

fn paid_carrier(store: &mut Store, raw: &[u8]) -> Option<(u64, Vec<u8>)> {
    if !mob_backpacks::plain_for_stash(raw) {
        return None;
    }
    let (tier, identity) = carrier(raw)?;
    match identity {
        Identity::Fresh => store.bind_fresh(raw, tier),
        Identity::Existing(id) => store
            .root_lockout(id, tier)
            .is_none()
            .then_some((id, raw.to_vec())),
    }
}

fn commit_pair(
    press: &ArchivePress<'_>,
    carrier: Vec<u8>,
    peer: Vec<u8>,
    archive: Vec<u8>,
) -> ArchiveDecision {
    let (cursor, slot) = if press.registered_on_cursor {
        (carrier, peer)
    } else {
        (peer, carrier)
    };
    ArchiveDecision::Commit {
        cursor,
        slot,
        archive,
    }
}

/// A charged key is the exact payment. It can enroll an existing empty
/// carrier as well as an unused one, but cannot be debited twice.
pub(super) fn inventory_secondary(press: &ArchivePress<'_>) -> ArchiveDecision {
    let (carrier, paid) = participants(press);
    let plan = || {
        let mut store = Store::decode(press.archive?)?;
        let group = held_target(paid)?;
        if !store.groups.contains_key(&group) {
            return None;
        }
        let (id, carrier) = paid_carrier(&mut store, carrier)?;
        let HeldLink { hand, extra: None } = store.enroll_held(id, press.player, paid).ok()? else {
            return None;
        };
        Some(commit_pair(press, carrier, hand, store.encode()?))
    };
    plan().unwrap_or(ArchiveDecision::Refuse)
}

pub(super) struct InventoryPresentation;

impl moddedmc_api::stack_interactions::ArchiveFeedbackObserver for InventoryPresentation {
    fn present(event: moddedmc_api::stack_interactions::ArchiveFeedback<'_>) {
        use linker_presentation::{InventoryFeedback, inventory};
        // A cursor Backpack can stash a Linker first. Even a real stash debit
        // must not be mistaken for the subsequent original enrollment gesture.
        if !transfers::QuickStash::yields_to_linker(&event.press) {
            return;
        }
        if event.paid {
            inventory(&event, InventoryFeedback::Paid);
        } else if let Some(reason) = enrollment_refusal(&event.press) {
            inventory(&event, reason);
        }
    }
}

fn enrollment_refusal(press: &ArchivePress<'_>) -> Option<linker_presentation::InventoryFeedback> {
    use linker_presentation::InventoryFeedback;
    let (bag, peer) = participants(press);
    let (_, paid) = held_single(peer)?;
    let kind = linker(&paid)?;
    let (tier, identity) = carrier(bag)?;
    if stack_fields(&paid)
        .is_some_and(|stack| linker_presentation::other_owner(&stack, &KEY_DOMAIN))
    {
        return Some(InventoryFeedback::Incompatible);
    }
    let Linker::Target(group) = kind else {
        return None;
    };
    let Identity::Existing(id) = identity else {
        return None;
    };
    let store = Store::decode(press.archive?)?;
    if store.root_lockout(id, tier).is_some() {
        return None;
    }
    if store.group_view(id, tier).is_some() {
        return Some(InventoryFeedback::AlreadyLinked);
    }
    store.groups.get(&group)?;
    let existing = store.bags.get(&id)?;
    (!empty_except(existing, None)).then_some(InventoryFeedback::HasContents)
}

struct BoundImages {
    carrier: Vec<u8>,
    peer: Vec<u8>,
    archive: Vec<u8>,
}

fn prepare_blank(press: &ArchivePress<'_>, carrier: &[u8], peer: &[u8]) -> Option<BoundImages> {
    let mut store = opened_archive(press.archive)?;
    let (id, carrier) = paid_carrier(&mut store, carrier)?;
    let key = store.enroll(id, press.player, peer, None).ok()??;
    // Retargeting an existing group still pays a real blank peer, even though
    // its membership is unchanged. Publish it with the same archive decision.
    store.transfer_revision = store.transfer_revision.checked_add(1)?;
    Some(BoundImages {
        carrier,
        peer: key,
        archive: store.encode()?,
    })
}

pub(super) struct BlankLink;

impl ArchiveInteraction for BlankLink {
    fn secondary(press: ArchivePress<'_>) -> ArchiveDecision {
        let (carrier, peer) = participants(&press);
        if linker(peer) != Some(Linker::Blank) || !transfers::QuickStash::yields_to_linker(&press) {
            return ArchiveDecision::Pass;
        }
        prepare_blank(&press, carrier, peer).map_or(ArchiveDecision::Refuse, |images| {
            commit_pair(&press, images.carrier, images.peer, images.archive)
        })
    }
}

pub(super) struct SplitBlankLink;

impl SplitArchiveBinding for SplitBlankLink {
    fn secondary(press: ArchivePress<'_>) -> ArchiveSplitBindingDecision {
        let (carrier, peer) = participants(&press);
        let Some((count, key)) = held_single(peer) else {
            return ArchiveSplitBindingDecision::Pass;
        };
        if count == 1
            || linker(&key) != Some(Linker::Blank)
            || !transfers::QuickStash::yields_to_linker(&press)
        {
            return ArchiveSplitBindingDecision::Pass;
        }
        prepare_blank(&press, carrier, &key).map_or(ArchiveSplitBindingDecision::Refuse, |images| {
            ArchiveSplitBindingDecision::Commit {
                carrier: images.carrier,
                peer: images.peer,
                archive: images.archive,
            }
        })
    }
}

/// A single blank cursor Linker and the fresh bag both gain their own native payload.
/// A stack of blanks needs another physical destination; it cannot use this operation.
pub(super) struct FreshPrimary;

impl moddedmc_api::stack_interactions::ArchiveInteraction for FreshPrimary {
    fn secondary(
        press: moddedmc_api::stack_interactions::ArchivePress<'_>,
    ) -> moddedmc_api::stack_interactions::ArchiveDecision {
        use moddedmc_api::stack_interactions::ArchiveDecision::{Pass, Refuse};
        let Some((count, single)) = held_single(press.cursor) else {
            return Refuse;
        };
        if matches!(linker(&single), Some(Linker::Target(_))) {
            return Pass;
        }
        if count != 1 || linker(&single) != Some(Linker::Blank) {
            return Refuse;
        }
        let store = match press.archive {
            None => Store::default(),
            Some(raw) => {
                let Some(s) = Store::decode(raw) else {
                    return Refuse;
                };
                s
            }
        };
        bind_inventory_bag(&press, store)
    }
}

fn bind_inventory_bag(
    press: &moddedmc_api::stack_interactions::ArchivePress<'_>,
    mut store: Store,
) -> moddedmc_api::stack_interactions::ArchiveDecision {
    use moddedmc_api::stack_interactions::ArchiveDecision::{Commit, Refuse};
    let Some((tier, Identity::Fresh)) = carrier(press.slot) else {
        return Refuse;
    };
    if !mob_backpacks::plain_for_stash(press.slot) {
        return Refuse;
    }
    let Some((id, bound)) = store.bind_fresh(press.slot, tier) else {
        return Refuse;
    };
    let Ok(HeldLink { hand, extra: None }) = store.enroll_held(id, press.player, press.cursor)
    else {
        return Refuse;
    };
    let Some(archive) = store.encode() else {
        return Refuse;
    };
    Commit {
        cursor: hand,
        slot: bound,
        archive,
    }
}

pub(super) fn splits_blank(raw: &[u8]) -> bool {
    held_single(raw)
        .is_some_and(|(count, single)| count > 1 && linker(&single) == Some(Linker::Blank))
}

pub(super) struct HeldLink {
    pub(super) hand: Vec<u8>,
    pub(super) extra: Stack,
}

impl Group {
    pub(super) fn primary(&self) -> u64 {
        self.primary
    }
}

fn linker(raw: &[u8]) -> Option<Linker> {
    if single_item_id(raw)?.as_str() != LINKER {
        return None;
    }
    let fields = stack_fields(raw)?;
    let Some(components) = fields.get("components") else {
        return Some(Linker::Blank);
    };
    let Value::Compound(components) = components else {
        return None;
    };
    if let Some(removed) = components.get("!minecraft:custom_data")
        && (components.contains_key("minecraft:custom_data")
            || !matches!(removed, Value::Compound(fields) if fields.is_empty()))
    {
        return None;
    }
    match components.get("minecraft:custom_data") {
        None => Some(Linker::Blank),
        Some(Value::Compound(data)) => match data.get("moddedmc:data") {
            None => Some(Linker::Blank),
            Some(Value::ByteArray(raw)) => {
                let bytes: Vec<_> = raw.iter().map(|v| *v as u8).collect();
                // Core's clear recipe accepts real bound keys for either
                // placed bank, without admitting them as Backpack group IDs.
                if let Some(id) = bytes.strip_prefix(b"SSB1").filter(|id| id.len() == 8) {
                    decode_id(id).map(|_| Linker::PlacedStorage)
                } else if let Some(id) = bytes.strip_prefix(b"SST1").filter(|id| id.len() == 8) {
                    decode_id(id).map(|_| Linker::PlacedTank)
                } else {
                    Some(Linker::Target(decode_id(
                        bytes
                            .strip_prefix(&KEY_DOMAIN)
                            .filter(|id| id.len() == 8)
                            .unwrap_or(&bytes),
                    )?))
                }
            }
            _ => None,
        },
        _ => None,
    }
}

fn set_target(raw: &[u8], target: Option<u64>) -> Option<Vec<u8>> {
    let previous = linker(raw)?;
    let mut fields = stack_fields(raw)?;
    let Value::Compound(components) = fields
        .entry("components".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    components.remove("!minecraft:custom_data");
    let Value::Compound(data) = components
        .entry("minecraft:custom_data".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    if let Some(id) = target {
        data.insert(
            "moddedmc:data".into(),
            Value::ByteArray(fastnbt::ByteArray::new(
                KEY_DOMAIN
                    .into_iter()
                    .chain(id.to_le_bytes())
                    .map(|v| v as i8)
                    .collect(),
            )),
        );
    } else {
        data.remove("moddedmc:data");
        linker_presentation::clear_target(data);
        // Cleared Backpack and Tank keys can restack with a fresh blank.
        // Preserve authored data and the existing placed item-Storage format.
        if matches!(previous, Linker::Target(_) | Linker::PlacedTank) && data.is_empty() {
            components.remove("minecraft:custom_data");
        }
    }
    fastnbt::to_bytes(&fields).ok()
}

fn is_backpack(raw: &[u8]) -> bool {
    item_id(raw).is_some_and(|id| super::tier(&id).is_some())
}

impl Store {
    pub fn group_view(&self, endpoint: u64, carrier_tier: u8) -> Option<View> {
        self.groups.iter().find_map(|(&id, group)| {
            group.endpoints.contains(&endpoint).then_some(View {
                group: id,
                canonical: group.primary,
                generation: group.generation,
                carrier_tier,
            })
        })
    }

    pub fn canonical(&self, endpoint: u64) -> u64 {
        self.group_view(endpoint, 0)
            .map_or(endpoint, |view| view.canonical)
    }

    pub(super) fn clone_linked_endpoint(&mut self, endpoint: u64, tier: u8) -> Option<u64> {
        let view = self.group_view(endpoint, tier)?;
        let generation = view.generation.checked_add(1)?;
        let id = self.reserve(tier)?;
        let group = self.groups.get_mut(&view.group)?;
        group.endpoints.insert(id);
        group.generation = generation;
        Some(id)
    }

    pub(super) fn rekey_endpoint(&mut self, old: u64, new: u64) -> Option<()> {
        if let Some(view) = self.group_view(old, 0) {
            let group = self.groups.get_mut(&view.group)?;
            group.generation = group.generation.checked_add(1)?;
            group.endpoints.remove(&old);
            group.endpoints.insert(new);
            if group.primary == old {
                group.primary = new;
            }
        }
        Some(())
    }

    // A linked endpoint can be held loose, placed, or kept in one physical
    // item slot of an Inception bag. The slot does not add an endpoint or
    // grant access to the parent bank through an independent child carrier.
    fn valid_linked_member_location(&self, endpoint: u64, tier: u8) -> bool {
        let mut holders = self.bags.iter().flat_map(|(&id, bag)| {
            bag.references()
                .filter(move |&child| child == endpoint)
                .map(move |_| (id, bag))
        });
        let Some((holder, bag)) = holders.next() else {
            return true;
        };
        holders.next().is_none()
            && bag.valid()
            && bag.has_inception()
            && !self.nested(holder)
            && !self.placed.contains_key(&endpoint)
            && self.linked_child_allowed(endpoint, holder)
            && bag
                .items
                .iter()
                .flatten()
                .any(|raw| single_bag(raw) == Some((endpoint, tier)))
    }

    // The primary owns the inventory and upgrade images. A linked Inception
    // primary can retain a leaf child in a distinct bank, but cannot make a
    // copy of that child, contain its own alias, or nest another parent.
    fn valid_linked_primary(&self, id: u64, bag: &Bag) -> bool {
        if bag.has_inception() && self.nested(id) {
            return false;
        }
        if !bag.has_children() {
            return true;
        }
        if !bag.has_inception() || bag.upgrades.iter().flatten().any(|raw| is_backpack(raw)) {
            return false;
        }
        bag.items
            .iter()
            .flatten()
            .filter(|raw| is_backpack(raw))
            .all(|raw| match carrier(raw) {
                Some((_, Identity::Fresh)) => true,
                Some((tier, Identity::Existing(child))) => {
                    child != id
                        && self.linked_child_allowed(child, id)
                        && self.record_lockout(child, tier).is_none()
                        && self.unique_nested_reference(child)
                        && self.bags.get(&child).is_some_and(|child| {
                            child.tier == tier && !child.has_inception() && !child.has_children()
                        })
                }
                None => false,
            })
    }

    pub fn valid_groups(&self) -> bool {
        let mut seen = BTreeSet::new();
        self.groups.iter().all(|(&id, group)| {
            id != 0
                && !self.bags.contains_key(&id)
                && group.generation > 0
                && group.endpoints.contains(&group.primary)
                && group.endpoints.iter().all(|endpoint| {
                    seen.insert(*endpoint)
                        && self.bags.get(endpoint).is_some_and(|bag| {
                            bag.valid()
                                && self.valid_linked_member_location(*endpoint, bag.tier)
                                && if *endpoint == group.primary {
                                    self.valid_linked_primary(*endpoint, bag)
                                } else {
                                    !bag.has_children()
                                        && !bag.has_inception()
                                        && empty_except(bag, None)
                                }
                        })
                })
        })
    }

    /// The linker is already inside a managed backpack slot. No external
    /// carrier or player slot is rewritten: the caller persists the entire
    /// Store once, then reopens the menu. A future journal adapter can call
    /// the same admission rules with physical-slot/block preimages instead.
    pub fn link_slot(
        &mut self,
        endpoint: u64,
        owner: [u8; 16],
        expected: &Stack,
    ) -> Result<(), &'static str> {
        let backing = self.canonical(endpoint);
        let bag = self.bags.get(&backing).ok_or("Missing backpack storage.")?;
        if !same_stack(&bag.items[0], expected) {
            return Err("Linker slot changed. Reopen the backpack.");
        }
        let raw = expected
            .as_deref()
            .ok_or("Put one Ender Linker in the first slot.")?;
        let replacement = self.enroll(endpoint, owner, raw, Some(0))?;
        // The secondary has its own empty physical record, not the canonical one.
        self.bags.get_mut(&backing).unwrap().items[0] = replacement;
        Ok(())
    }

    pub(super) fn enroll_held(
        &mut self,
        endpoint: u64,
        owner: [u8; 16],
        raw: &[u8],
    ) -> Result<HeldLink, &'static str> {
        let (count, single) = held_single(raw).ok_or("Use a valid Ender Linker stack.")?;
        // Plan the remainder before enrolling: an error must not change the group.
        let remainder = transfers::counted(raw, count - 1).ok_or("Invalid linker data.")?;
        let result = self.enroll(endpoint, owner, &single, None)?;
        Ok(if count == 1 {
            HeldLink {
                hand: result.unwrap_or_default(),
                extra: None,
            }
        } else {
            // An unbound stack produces one target item. A target stack consumes
            // just one unit when it adds a secondary and produces no extra item.
            HeldLink {
                hand: remainder,
                extra: result,
            }
        })
    }

    pub(super) fn enroll(
        &mut self,
        endpoint: u64,
        owner: [u8; 16],
        raw: &[u8],
        linker_slot: Option<usize>,
    ) -> Result<Stack, &'static str> {
        let backing = self.canonical(endpoint);
        let bag = self.bags.get(&backing).ok_or("Missing backpack storage.")?;
        if self.nested(endpoint) || !self.valid_linked_primary(backing, bag) {
            return Err("A linked Inception primary can only own distinct, non-nesting children.");
        }
        let state = linker(raw).ok_or("Use one valid Ender Linker.")?;
        match (self.group_view(endpoint, 0), state) {
            (_, Linker::PlacedStorage | Linker::PlacedTank) => {
                Err("That Ender Linker belongs to placed Storage.")
            }
            (Some(view), Linker::Blank) => set_target(raw, Some(view.group))
                .map(Some)
                .ok_or("Invalid linker data."),
            (Some(_), Linker::Target(_)) => Err("Backpack is already linked."),
            (None, Linker::Blank) => {
                let id = self
                    .next_id()
                    .ok_or("Linked storage identity limit reached.")?;
                let replacement = set_target(raw, Some(id)).ok_or("Invalid linker data.")?;
                self.next = id;
                self.groups.insert(
                    id,
                    Group {
                        owner,
                        primary: endpoint,
                        endpoints: BTreeSet::from([endpoint]),
                        generation: 1,
                    },
                );
                Ok(Some(replacement))
            }
            (None, Linker::Target(id)) => {
                if !empty_except(bag, linker_slot) {
                    return Err("A secondary backpack must have no other contents or upgrades.");
                }
                let group = self
                    .groups
                    .get_mut(&id)
                    .ok_or("Linker target no longer exists.")?;
                let generation = group
                    .generation
                    .checked_add(1)
                    .ok_or("Group revision limit reached.")?;
                group.endpoints.insert(endpoint);
                group.generation = generation;
                Ok(None)
            }
        }
    }

    pub fn clear_linker(&mut self, endpoint: u64, expected: &Stack) -> Result<(), &'static str> {
        let backing = self.canonical(endpoint);
        let bag = self
            .bags
            .get_mut(&backing)
            .ok_or("Missing backpack storage.")?;
        if !same_stack(&bag.items[0], expected) {
            return Err("Linker slot changed. Reopen the backpack.");
        }
        let raw = expected
            .as_deref()
            .ok_or("Put a bound Ender Linker in the first slot.")?;
        if !is_bound(raw) {
            return Err("Put a bound Ender Linker in the first slot.");
        }
        bag.items[0] = Some(set_target(raw, None).ok_or("Invalid linker data.")?);
        Ok(())
    }

    /// Explicit secondary detach retains canonical contents and restores its
    /// own empty bag. The source forbids ordinary primary unregister.
    pub fn unlink_secondary(&mut self, view: View, endpoint: u64) -> Result<(), &'static str> {
        if self.group_view(endpoint, view.carrier_tier) != Some(view) {
            return Err("Linked storage changed. Reopen the backpack.");
        }
        let group = self
            .groups
            .get_mut(&view.group)
            .ok_or("Group is missing.")?;
        if group.primary == endpoint {
            return Err("The primary backpack cannot be unlinked.");
        }
        let generation = group
            .generation
            .checked_add(1)
            .ok_or("Group revision limit reached.")?;
        group.endpoints.remove(&endpoint);
        group.generation = generation;
        Ok(())
    }

    pub fn matches_page(&self, ctx: Context, before: &[Stack]) -> bool {
        self.valid_context(ctx)
            && self
                .bags
                .get(&self.canonical(ctx.bag))
                .and_then(|bag| bag.page(ctx.page))
                .is_some_and(|current| {
                    current.len() == before.len()
                        && current.iter().zip(before).all(|(a, b)| same_stack(a, b))
                })
    }
}

fn empty_except(bag: &Bag, exception: Option<usize>) -> bool {
    bag.captured_mobs.is_empty()
        && bag
            .items
            .iter()
            .enumerate()
            .all(|(slot, stack)| Some(slot) == exception || stack.is_none())
        && bag.upgrades.iter().all(Option::is_none)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blank(count: i32) -> Vec<u8> {
        fastnbt::to_bytes(&HashMap::from([
            ("id", Value::String(LINKER.into())),
            ("count", Value::Int(count)),
            (
                "components",
                Value::Compound(HashMap::from([(
                    "minecraft:custom_data".into(),
                    Value::Compound(HashMap::from([("LinkerMark".into(), Value::Int(37))])),
                )])),
            ),
        ]))
        .unwrap()
    }

    #[test]
    fn primary_group_keeps_distinct_leaf_banks_and_rejects_its_own_alias() {
        let mut store = Store::default();
        let parent = store.reserve(2).unwrap();
        let child = store.reserve(1).unwrap();
        let alias = store.reserve(0).unwrap();
        let raw = marker("sophisticatedbackpacks:copper_backpack").unwrap();
        let primary = store.bags.get_mut(&parent).unwrap();
        primary.upgrades[0] = marker(INCEPTION);
        primary.items[0] = Some(with_new_identity(&raw, child).unwrap());

        let key = store
            .enroll(parent, [0; 16], &blank(1), None)
            .unwrap()
            .unwrap();
        assert!(store.enroll(alias, [0; 16], &key, None).unwrap().is_none());
        let saved = Store::decode(&store.encode().unwrap()).unwrap();
        assert_eq!(saved.canonical(alias), parent);
        assert!(saved.unique_nested_reference(child));
        assert_eq!(
            saved.bags[&parent].items[0].as_deref().and_then(single_bag),
            Some((child, 1))
        );

        let mut crossed = saved;
        let linked_child = crossed.reserve(1).unwrap();
        assert!(
            crossed
                .enroll(linked_child, [0; 16], &blank(1), None)
                .unwrap()
                .is_some()
        );
        crossed.bags.get_mut(&parent).unwrap().items[1] =
            Some(with_new_identity(&raw, linked_child).unwrap());
        let two_banks = Store::decode(&crossed.encode().unwrap()).unwrap();
        assert_eq!(two_banks.canonical(linked_child), linked_child);
        assert!(two_banks.unique_nested_reference(linked_child));

        let mut deep = two_banks.clone();
        deep.bags.get_mut(&linked_child).unwrap().upgrades[0] = marker(INCEPTION);
        assert!(Store::decode(&deep.encode().unwrap()).is_none());

        let mut cycle = two_banks;
        let own_alias = marker("sophisticatedbackpacks:backpack").unwrap();
        cycle.bags.get_mut(&parent).unwrap().items[1] =
            Some(with_new_identity(&own_alias, alias).unwrap());
        assert!(Store::decode(&cycle.encode().unwrap()).is_none());
    }

    #[test]
    fn linked_child_survives_save_reopen_without_allowing_a_second_reference() {
        let mut store = Store::default();
        store.bags.insert(1, Bag::new(1));
        store.bags.insert(2, Bag::new(0));
        store.bags.insert(3, Bag::new(2));
        let key = store.enroll(1, [0; 16], &blank(1), None).unwrap().unwrap();
        assert!(store.enroll(2, [0; 16], &key, None).unwrap().is_none());
        let paid = with_new_identity(
            &marker("sophisticatedbackpacks:copper_backpack").unwrap(),
            1,
        )
        .unwrap();
        let holder = store.bags.get_mut(&3).unwrap();
        holder.upgrades[0] = marker(INCEPTION);
        holder.items[0] = Some(paid.clone());
        let reopened = Store::decode(&store.encode().unwrap()).unwrap();
        assert_eq!(reopened.canonical(2), 1);
        assert!(reopened.nested(1));
        assert_eq!(reopened.bags[&3].items[0].as_deref(), Some(paid.as_slice()));

        let mut duplicate = reopened.clone();
        duplicate.bags.get_mut(&3).unwrap().items[1] = Some(paid.clone());
        assert!(Store::decode(&duplicate.encode().unwrap()).is_none());

        let mut stacked = reopened;
        stacked.bags.get_mut(&3).unwrap().items[0] = Some(transfers::counted(&paid, 2).unwrap());
        assert!(Store::decode(&stacked.encode().unwrap()).is_none());
    }

    #[test]
    fn ordinary_creative_clone_excludes_foreign_linked_child_not_ordinary_child() {
        let mut store = Store::default();
        let linked = store.reserve(1).unwrap();
        let alias = store.reserve(0).unwrap();
        let parent = store.reserve(2).unwrap();
        let ordinary = store.reserve(1).unwrap();
        let key = store
            .enroll(linked, [0; 16], &blank(1), None)
            .unwrap()
            .unwrap();
        assert!(store.enroll(alias, [0; 16], &key, None).unwrap().is_none());

        let copper = marker("sophisticatedbackpacks:copper_backpack").unwrap();
        let linked_stack = with_new_identity(&copper, linked).unwrap();
        let ordinary_stack = with_new_identity(&copper, ordinary).unwrap();
        let gold = transfers::counted(&marker("minecraft:gold_ingot").unwrap(), 7).unwrap();
        let diamonds = transfers::counted(&marker("minecraft:diamond").unwrap(), 2).unwrap();
        let emeralds = transfers::counted(&marker("minecraft:emerald").unwrap(), 5).unwrap();
        store.bags.get_mut(&linked).unwrap().items[0] = Some(gold.clone());
        store.bags.get_mut(&ordinary).unwrap().items[0] = Some(diamonds.clone());
        {
            let bag = store.bags.get_mut(&parent).unwrap();
            bag.upgrades[0] = marker(INCEPTION);
            bag.items[0] = Some(linked_stack.clone());
            bag.items[1] = Some(ordinary_stack.clone());
            bag.items[2] = Some(emeralds.clone());
        }

        // The original is an admitted ordinary Inception parent with a valid
        // foreign linked leaf; the copy must not mistake any endpoint for an
        // independent bank or remove the original reference.
        let mut store = Store::decode(&store.encode().unwrap()).unwrap();
        let linked_view = store.group_view(linked, 1).unwrap();
        let alias_view = store.group_view(alias, 0).unwrap();
        assert_eq!(linked_view.group, alias_view.group);
        assert_eq!(store.canonical(alias), linked);
        assert!(store.group_view(parent, 2).is_none());
        let source = Parent {
            bag: parent,
            tier: 2,
            slot: 0,
            link: None,
        };
        assert!(store.child_lockout(linked, 1, source).is_none());
        let before_count = store.bags.len();

        // Invalid source custody still refuses the whole proposal and changes
        // neither records nor identities. Exclusion is not a stale-data bypass.
        let mut duplicate = store.clone();
        duplicate.bags.get_mut(&parent).unwrap().items[3] = Some(linked_stack.clone());
        let before = duplicate.encode().unwrap();
        assert!(duplicate.clone_placement_storage(parent, 2).is_none());
        assert_eq!(duplicate.encode().unwrap(), before);

        let copy = store.clone_placement_storage(parent, 2).unwrap();
        let copied_raw = store.bags[&copy].items[1].as_deref().unwrap();
        let (copied_child, copied_tier) = single_bag(copied_raw).unwrap();
        assert_eq!(copied_tier, 1);
        assert_ne!(copy, parent);
        assert_ne!(copied_child, ordinary);
        assert_eq!(store.bags.len(), before_count + 2);
        assert!(store.bags[&copy].items[0].is_none());
        assert_eq!(store.bags[&copy].items[2].as_ref(), Some(&emeralds));
        assert_eq!(store.bags[&copied_child].items[0].as_ref(), Some(&diamonds));
        assert!(store.group_view(copied_child, 1).is_none());
        assert_eq!(store.bags[&parent].items[0].as_ref(), Some(&linked_stack));
        assert_eq!(store.bags[&parent].items[1].as_ref(), Some(&ordinary_stack));
        assert_eq!(store.bags[&parent].items[2].as_ref(), Some(&emeralds));
        assert_eq!(store.bags[&ordinary].items[0].as_ref(), Some(&diamonds));
        assert_eq!(store.bags[&linked].items[0].as_ref(), Some(&gold));
        assert_eq!(store.group_view(linked, 1), Some(linked_view));
        assert_eq!(store.group_view(alias, 0), Some(alias_view));

        let reopened = Store::decode(&store.encode().unwrap()).unwrap();
        assert!(reopened.bags[&copy].items[0].is_none());
        assert_eq!(reopened.bags[&copy].items[2].as_ref(), Some(&emeralds));
        assert_eq!(
            reopened.bags[&copied_child].items[0].as_ref(),
            Some(&diamonds)
        );
        assert_eq!(
            reopened.bags[&parent].items[0].as_ref(),
            Some(&linked_stack)
        );
        assert_eq!(reopened.bags[&linked].items[0].as_ref(), Some(&gold));
        assert_eq!(reopened.group_view(alias, 0), Some(alias_view));
    }

    #[test]
    fn placed_linker_pays_one_unit_per_binding_or_join() {
        let mut store = Store {
            next: 2,
            ..Store::default()
        };
        store.bags.insert(1, Bag::new(0));
        store.bags.insert(2, Bag::new(0));
        let blank_stack = blank(3);
        let result = store.enroll_held(1, [0; 16], &blank_stack).unwrap();
        assert_eq!(transfers::amount(&result.hand), Some(2));
        assert!(held_target(&result.hand).is_none());
        let bound = result.extra.unwrap();
        let group = target(&bound).unwrap();
        assert_eq!(store.group_view(1, 0).unwrap().group, group);
        assert_eq!(custom_data(&bound).unwrap()["LinkerMark"], Value::Int(37));
        let bound_stack = transfers::counted(&bound, 2).unwrap();
        let result = store.enroll_held(2, [0; 16], &bound_stack).unwrap();
        assert_eq!(transfers::amount(&result.hand), Some(1));
        assert_eq!(target(&result.hand), Some(group));
        assert!(result.extra.is_none());
        assert_eq!(store.group_view(2, 0).unwrap().group, group);
    }

    #[test]
    fn clear_recipe_clears_one_linker_and_rejects_extra_inputs_or_blank() {
        let blank = blank(1);
        let bound = set_target(&blank, Some(3)).unwrap();
        let stack = transfers::counted(&bound, 3).unwrap();
        let recipe = |grid| crafting::NativeRecipe {
            serializer: CLEAR_RECIPE,
            recipe: CLEAR_RECIPE,
            width: 2,
            height: 2,
            grid,
        };
        let cleared = clear_craft(&recipe(vec![&[], &stack, &[], &[]])).unwrap();
        assert_eq!(transfers::amount(&cleared.result), Some(1));
        assert_eq!(linker(&cleared.result), Some(Linker::Blank));
        assert_eq!(
            custom_data(&cleared.result).unwrap()["LinkerMark"],
            Value::Int(37)
        );
        assert!(cleared.remainders.is_empty());
        assert!(clear_craft(&recipe(vec![&stack, &blank, &[], &[]])).is_none());
        assert!(clear_craft(&recipe(vec![&blank, &[], &[], &[]])).is_none());
    }
}

#[cfg(test)]
mod clear_stack_regression {
    use super::*;

    fn from_fields(fields: HashMap<String, Value>) -> Vec<u8> {
        fastnbt::to_bytes(&fields).unwrap()
    }

    fn blank() -> Vec<u8> {
        from_fields(HashMap::from([
            ("id".into(), Value::String(LINKER.into())),
            ("count".into(), Value::Int(1)),
        ]))
    }

    fn clear_one(input: &[u8]) -> Vec<u8> {
        let result = clear_craft(&crafting::NativeRecipe {
            serializer: CLEAR_RECIPE,
            recipe: CLEAR_RECIPE,
            width: 2,
            height: 2,
            grid: vec![&[], input, &[], &[]],
        })
        .unwrap();
        assert!(result.remainders.is_empty());
        assert_eq!(transfers::amount(&result.result), Some(1));
        assert_eq!(linker(&result.result), Some(Linker::Blank));
        result.result
    }

    #[test]
    fn a_cleared_plain_backpack_linker_has_the_fresh_blank_component_patch() {
        let fresh = blank();
        let bound = set_target(&fresh, Some(3)).unwrap();
        let stack = transfers::counted(&bound, 3).unwrap();
        let cleared = clear_one(&stack);
        let components = |raw: &[u8]| {
            let mut fields = stack_fields(raw).unwrap();
            match fields.remove("components") {
                None => HashMap::new(),
                Some(Value::Compound(components)) => components,
                other => panic!("unexpected component patch: {other:?}"),
            }
        };
        assert_eq!(components(&cleared), components(&fresh));
        assert_eq!(single_item_id(&cleared).as_deref(), Some(LINKER));
        assert_eq!(held_target(&stack), Some(3));
        assert_eq!(transfers::amount(&stack), Some(3));
    }

    #[test]
    fn clearing_keeps_authored_custom_data_names_and_lore() {
        let mut fields = stack_fields(&blank()).unwrap();
        fields.insert(
            "components".into(),
            Value::Compound(HashMap::from([
                (
                    "minecraft:custom_name".into(),
                    Value::String("Survey".into()),
                ),
                (
                    "minecraft:lore".into(),
                    Value::List(vec![Value::String("Keep this line".into())]),
                ),
                (
                    "minecraft:custom_data".into(),
                    Value::Compound(HashMap::from([
                        ("SurveyMark".into(), Value::Long(37)),
                        (
                            "Nested".into(),
                            Value::Compound(HashMap::from([(
                                "Signal".into(),
                                Value::String("west".into()),
                            )])),
                        ),
                    ])),
                ),
            ])),
        );
        let authored = from_fields(fields.clone());
        let bound = set_target(&authored, Some(3)).unwrap();
        assert_eq!(stack_fields(&clear_one(&bound)), Some(fields));
    }

    #[test]
    fn placed_tank_linker_only_clears_the_known_nonzero_target() {
        let target = |id: u64| {
            let mut fields = stack_fields(&blank()).unwrap();
            let bytes = b"SST1"
                .iter()
                .copied()
                .chain(id.to_le_bytes())
                .map(|byte| byte as i8)
                .collect();
            fields.insert(
                "components".into(),
                Value::Compound(HashMap::from([(
                    "minecraft:custom_data".into(),
                    Value::Compound(HashMap::from([(
                        "moddedmc:data".into(),
                        Value::ByteArray(fastnbt::ByteArray::new(bytes)),
                    )])),
                )])),
            );
            from_fields(fields)
        };
        let tank = target(19);
        assert_eq!(linker(&tank), Some(Linker::PlacedTank));
        assert_eq!(held_target(&tank), None);
        assert_eq!(custom_data(&clear_one(&tank)), None);
        assert_eq!(linker(&target(0)), None);
    }

    #[test]
    fn placed_storage_linker_clear_keeps_its_existing_component_shape() {
        let mut payload = b"SSB1".to_vec();
        payload.extend_from_slice(&19u64.to_le_bytes());
        let mut fields = stack_fields(&blank()).unwrap();
        fields.insert(
            "components".into(),
            Value::Compound(HashMap::from([(
                "minecraft:custom_data".into(),
                Value::Compound(HashMap::from([(
                    "moddedmc:data".into(),
                    Value::ByteArray(fastnbt::ByteArray::new(
                        payload.into_iter().map(|b| b as i8).collect(),
                    )),
                )])),
            )])),
        );
        let placed_storage = from_fields(fields);
        assert_eq!(linker(&placed_storage), Some(Linker::PlacedStorage));
        assert_eq!(
            custom_data(&clear_one(&placed_storage)),
            Some(HashMap::new())
        );
    }
}
