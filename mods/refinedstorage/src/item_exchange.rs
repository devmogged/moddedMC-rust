//! Plan an exact movement at an External Storage slot. The caller publishes
//! its own block entity edit and this movement together, or neither.
use crate::{
    Runtime, Stack,
    mixed_export::native_stack,
    storage_policy::Moved,
    transfer::{self, Endpoint, External, Provider},
};
use moddedmc_api::{
    Pos,
    containers::{self, Container},
    content::{EntitySnapshot, UNLOADED_STATE, World},
    multi_entity_cas::Participant,
};

pub(super) struct ExternalSlots<'w> {
    container: Container<'w>,
    world: World<'w>,
    endpoint: Endpoint,
    state: u32,
    pub size: u32,
}

pub(super) enum Change<'w> {
    Entity {
        site: Pos,
        before: EntitySnapshot,
        replacement: Vec<u8>,
    },
    Slot {
        endpoint: Endpoint,
        container: Container<'w>,
        slot: u32,
        state: u32,
        expected: Vec<u8>,
        raw: Vec<u8>,
        insert: bool,
    },
}

/// The actual one-item debit and complete source change. Keep the quote's
/// refusal/empty distinction in its two Option layers, without boxing this
/// large value on the physical placement path.
pub(super) type ExactDebit<'w> = (Stack, Change<'w>);

type CataloguePlan = (Moved, Vec<u8>);

pub(crate) fn changed_image(before: &[u8], after: &[u8]) -> bool {
    fastnbt::from_bytes::<crate::settings::Compound>(before)
        .ok()
        .zip(fastnbt::from_bytes::<crate::settings::Compound>(after).ok())
        .is_some_and(|(before, after)| before != after)
}

impl Change<'_> {
    pub fn storage(&self) -> containers::LinkedItemEnd<'_> {
        match self {
            Self::Entity {
                site,
                before,
                replacement,
            } => containers::LinkedItemEnd::Content(Participant {
                position: *site,
                expected: before,
                replacement,
            }),
            Self::Slot {
                endpoint,
                slot,
                state,
                expected,
                ..
            } => containers::LinkedItemEnd::Native {
                position: endpoint.pos,
                state: *state,
                slot: *slot,
                face: endpoint.face,
                expected,
            },
        }
    }

    pub fn commit(&self, api: Runtime, world: World<'_>, other: Participant<'_>) -> bool {
        match self {
            Self::Entity {
                site,
                before,
                replacement,
            } => api.multi_entity_cas.compare(
                world,
                &[
                    other,
                    Participant {
                        position: *site,
                        expected: before,
                        replacement,
                    },
                ],
            ),
            Self::Slot {
                container,
                slot,
                state,
                expected,
                raw,
                insert,
                ..
            } => api
                .mixed_item
                .compare(container, *slot, *state, expected, raw, *insert, &[other]),
        }
    }
}

impl<'w> ExternalSlots<'w> {
    pub fn open(api: Runtime, world: World<'w>, endpoint: Endpoint) -> Option<Self> {
        let mut state = [UNLOADED_STATE];
        if !world.read(&[endpoint.pos], &mut state) || state[0] == UNLOADED_STATE {
            return None;
        }
        let container = api.containers.at(world, endpoint.pos, endpoint.face)?;
        let size = container.slots().filter(|n| *n <= 256)?;
        Some(Self {
            container,
            world,
            endpoint,
            state: state[0],
            size,
        })
    }

    /// A catalogue or machine-empty check must not open deferred loot merely to inspect it.
    pub fn readable(api: Runtime, world: World<'w>, endpoint: Endpoint) -> Option<()> {
        let mut state = [UNLOADED_STATE];
        if !world.read(&[endpoint.pos], &mut state) {
            return None;
        }
        let description = api.content.describe_state(state[0])?;
        let name = description.split('[').next()?.strip_prefix("minecraft:");
        if let Some(name) = name
            && (matches!(
                name,
                "chest"
                    | "trapped_chest"
                    | "barrel"
                    | "hopper"
                    | "dispenser"
                    | "dropper"
                    | "shulker_box"
                    | "decorated_pot"
                    | "crafter"
            ) || name.ends_with("_shulker_box")
                || name.ends_with("copper_chest"))
        {
            if let Ok(preflight) = containers::require_catalogue_bucket() {
                if !preflight.can_inspect_native(world, endpoint.pos, state[0]) {
                    return None;
                }
            } else if matches!(name, "chest" | "trapped_chest") || name.ends_with("copper_chest") {
                let read = containers::require_archive_slot_transfer().ok()?;
                if !read.checkpointable_at(world, endpoint.pos, endpoint.face, 0)
                    || ((description.contains("type=left") || description.contains("type=right"))
                        && !read.checkpointable_at(world, endpoint.pos, endpoint.face, 27))
                {
                    return None;
                }
            } else if name == "decorated_pot" {
                // Older hosts can unpack even on lookup and cannot inspect this container first.
                return None;
            }
        }
        Some(())
    }

    pub fn open_readonly(api: Runtime, world: World<'w>, endpoint: Endpoint) -> Option<Self> {
        Self::readable(api, world, endpoint)?;
        Self::open(api, world, endpoint)
    }
    /// Pair the actual local sided inventory with a validated remote cell.
    /// Registered neighbors quote in their own tick; the remote cell never
    /// borrows a foreign provider callback to construct its half of the move.
    pub fn move_linked(
        &self,
        api: Runtime,
        remote: (crate::bridge::MachineLink, &crate::storage_policy::Target),
        slot: u32,
        (item, amount): (&Stack, u32),
        into_network: bool,
        actor: &str,
    ) -> Option<u32> {
        let (link, target) = remote;
        if self.world.entity_snapshot(self.endpoint.pos).is_some() {
            return self.move_linked_registered(
                api,
                remote,
                slot,
                (item, amount),
                into_network,
                actor,
            );
        }
        let (_, capacity, slot_edit @ Change::Slot { .. }) = self.plan(
            slot,
            &External::default(),
            item,
            amount,
            !into_network,
            false,
        )?
        else {
            return None;
        };
        let transfer = containers::require_linked_item_transfer().ok()?;
        link.with_target(api, self.world, target.site, |world| {
            let (before, replacement, change) =
                target.prepare_move_as(world, item, capacity, into_network, Some(actor))?;
            if change.accepted > capacity || (!into_network && change.stored != change.accepted) {
                return None;
            }
            let disk = containers::LinkedItemEnd::Content(Participant {
                position: target.site,
                expected: &before,
                replacement: &replacement,
            });
            let moved = native_stack(item, change.accepted)?;
            let settled = if into_network {
                transfer.compare(self.world, slot_edit.storage(), world, disk, &moved)
            } else {
                transfer.compare(world, disk, self.world, slot_edit.storage(), &moved)
            };
            settled.then_some(change.accepted)
        })
    }

    fn move_linked_registered(
        &self,
        api: Runtime,
        (link, target): (crate::bridge::MachineLink, &crate::storage_policy::Target),
        slot: u32,
        (item, amount): (&Stack, u32),
        into_network: bool,
        actor: &str,
    ) -> Option<u32> {
        enum LinkedResult {
            Paid(u32),
            NeedsExact(u32),
        }

        let prepare = |limit| {
            let policy = External::default();
            let (amount, before, replacement) = if into_network {
                let (stack, before, after) = self.task_extract(slot, &policy, item, limit)?;
                (stack.count, before, after)
            } else {
                self.task_return(&policy, item, limit)?
            };
            Some((
                amount,
                Change::Entity {
                    site: self.endpoint.pos,
                    before,
                    replacement,
                },
            ))
        };
        let transfer = containers::require_linked_item_transfer().ok()?;
        let settle = |amount, local: &Change<'_>| {
            link.with_target(api, self.world, target.site, |world| {
                let (before, replacement, change) =
                    target.prepare_move_as(world, item, amount, into_network, Some(actor))?;
                if change.accepted == 0
                    || change.accepted > amount
                    || (!into_network && change.stored != change.accepted)
                {
                    return None;
                }
                if change.accepted != amount {
                    return Some(LinkedResult::NeedsExact(change.accepted));
                }
                let disk = containers::LinkedItemEnd::Content(Participant {
                    position: target.site,
                    expected: &before,
                    replacement: &replacement,
                });
                let moved = native_stack(item, amount)?;
                let paid = if into_network {
                    transfer.compare(self.world, local.storage(), world, disk, &moved)
                } else {
                    transfer.compare(world, disk, self.world, local.storage(), &moved)
                };
                paid.then_some(LinkedResult::Paid(amount))
            })
        };

        let (n, local) = prepare(amount)?;
        let paid = match settle(n, &local)? {
            LinkedResult::Paid(amount) => amount,
            LinkedResult::NeedsExact(requested) => {
                // Requote outside the borrowed world. The next compare
                // independently rechecks the real link, disk and local preimage.
                let (n, local) = prepare(requested)?;
                let LinkedResult::Paid(amount) = settle(n, &local)? else {
                    return None;
                };
                amount
            }
        };
        self.world.update_comparator_output(self.endpoint.pos);
        Some(paid)
    }

    pub fn sample(&self, slot: u32) -> Option<Option<Stack>> {
        match self.container.stack(slot) {
            Some(raw) => Stack::parse(&raw).map(Some),
            None => Some(None),
        }
    }

    /// The registered owner supplies the exact after-image of a *single* provider.
    /// A live view alone cannot authorize a reservation, and an accepted input
    /// may be a deliberate void rather than a place to return stock.
    pub fn task_extract(
        &self,
        slot: u32,
        policy: &External,
        want: &Stack,
        limit: u32,
    ) -> Option<(Stack, EntitySnapshot, Vec<u8>)> {
        if !policy.permits_item(want, false) {
            return None;
        }
        let before = self.world.entity_snapshot(self.endpoint.pos)?;
        let sample = self.sample(slot)??;
        if !sample.same_item(want) {
            return None;
        }
        // Older registered hopper handlers simulate only a single item. The
        // wider quote comes from repeatedly applying that owner's registered
        // pure extractor to the prospective image, not from the visible count.
        let probe = Stack::parse(&self.container.extract(slot, 1, true)?)?;
        if probe.count != 1 || !probe.same_item(want) {
            return None;
        }
        let limit = u8::try_from(limit.min(sample.count).min(99)).ok()?;
        let plan = containers::require_item_plans().ok()?.extract(
            &self.container,
            &before,
            slot,
            limit,
        )?;
        let paid = Stack::parse(&plan.stack)?;
        (paid.same_item(want)
            && paid.count > 0
            && paid.count <= u32::from(limit)
            && changed_image(&before.nbt, &plan.entity))
        .then_some((paid, before, plan.entity))
    }

    /// Keep a resource change already planned in this same owner's cell when
    /// charging one exact item from its independent item side.
    pub fn extract_one_from_image(
        &self,
        before: &EntitySnapshot,
        slot: u32,
        item: &Stack,
    ) -> Option<Vec<u8>> {
        let change =
            containers::require_item_plans()
                .ok()?
                .extract(&self.container, before, slot, 1)?;
        let debit = Stack::parse(&change.stack)?;
        (debit.same_item(item) && debit.count == 1 && changed_image(&before.nbt, &change.entity))
            .then_some(change.entity)
    }

    pub fn task_return(
        &self,
        policy: &External,
        item: &Stack,
        limit: u32,
    ) -> Option<(u32, EntitySnapshot, Vec<u8>)> {
        if !policy.permits_item(item, true) || limit == 0 {
            return None;
        }
        let before = self.world.entity_snapshot(self.endpoint.pos)?;
        // Let the registered owner choose its physical ingress.
        let rest = self
            .container
            .insert_stacked(&native_stack(item, 1)?, true)?;
        if !rest.is_empty() {
            return None;
        }
        let mut amount = limit.min(99);
        loop {
            if let Some(after) = self.propose_items(&before, item, amount, true) {
                return Some((amount, before, after));
            }
            if amount == 1 {
                return None;
            }
            // A full offer may span slots, exceed the native stack size or fit
            // only partially. Pay one real item; leave the rest in the task.
            amount = 1;
        }
    }

    /// Credit the exact retained prefix of a harvest or loose item. A pure
    /// owner's acceptance alone does not prove retention: require its observable
    /// saved slot credit or the existing exact inverse before paying the offer.
    pub fn retained_return(
        &self,
        api: Runtime,
        item: &Stack,
        amount: u32,
    ) -> Option<(u32, EntitySnapshot, Vec<u8>)> {
        let before = self.world.entity_snapshot(self.endpoint.pos)?;
        let one = native_stack(item, 1)?;
        let max = api.stacks.info(&one)?.max_count;
        if amount == 0 || max == 0 || !self.container.insert_stacked(&one, true)?.is_empty() {
            return None;
        }
        let plans = containers::require_item_plans().ok()?;
        let mut staged = before.clone();
        let mut remaining = amount;
        for _ in 0..self.size {
            let initial = inventory_image(&staged.nbt)?;
            let Some((moved, next)) =
                containers::OfferAdmission::Prefix.plan(remaining.min(max), |count| {
                    let after =
                        plans.insert(&self.container, &staged, &native_stack(item, count)?)?;
                    let result = inventory_image(&after)?;
                    if inventory_count(&result, item)
                        .zip(inventory_count(&initial, item))
                        .and_then(|(after, before)| after.checked_sub(before))
                        == Some(u64::from(count))
                    {
                        return Some(after);
                    }
                    // Opaque owners may use another saved schema. Their existing
                    // exact reverse quote can still prove a non-void credit.
                    self.propose_items(&staged, item, count, true)
                })
            else {
                break;
            };
            staged.nbt = next;
            remaining -= moved;
            if remaining == 0 {
                break;
            }
        }
        (remaining < amount).then_some((amount - remaining, before, staged.nbt))
    }

    /// Fabric's StoragePatternProviderExternalPatternSink issues one transaction
    /// for the whole recipe input vector. Each registered owner's pure proposal
    /// sees the previous proposal, never a half-committed machine.
    pub fn machine_batch(
        &self,
        api: Runtime,
        before: &EntitySnapshot,
        inputs: &[(crate::autocrafting::Resource, u64)],
        require_stored: bool,
    ) -> Option<Vec<u8>> {
        if inputs.is_empty() {
            return None;
        }
        let mut staged = before.clone();
        for (resource, quantity) in inputs {
            let item = resource.item()?;
            let one = native_stack(item, 1)?;
            let max = u64::from(api.stacks.info(&one)?.max_count);
            if max == 0 || *quantity == 0 || !self.container.insert_stacked(&one, true)?.is_empty()
            {
                return None;
            }
            let mut remaining = *quantity;
            // Together the 81 released input positions hold at most 81 full
            // stacks of one ingredient. Refuse malformed unbounded amounts.
            if remaining > max.checked_mul(81)? {
                return None;
            }
            let split_slots = if require_stored && *quantity <= 16 && before.state == self.state {
                api.content
                    .describe_state(self.state)
                    .and_then(|state| guarded_machine_slots(&state))
                    .filter(|&slots| {
                        self.matches_guarded_machine_slots(slots)
                            && (slots == 27 || ordinary_split_profile(&before.nbt))
                    })
            } else {
                None
            };
            while remaining > 0 {
                let n = remaining.min(max);
                staged.nbt = self.propose_items_scoped(
                    &staged,
                    item,
                    u32::try_from(n).ok()?,
                    require_stored,
                    split_slots,
                )?;
                remaining -= n;
            }
        }
        Some(staged.nbt)
    }

    fn propose_items(
        &self,
        before: &EntitySnapshot,
        item: &Stack,
        amount: u32,
        require_stored: bool,
    ) -> Option<Vec<u8>> {
        self.propose_items_scoped(before, item, amount, require_stored, None)
    }

    fn propose_items_scoped(
        &self,
        before: &EntitySnapshot,
        item: &Stack,
        amount: u32,
        require_stored: bool,
        split_slots: Option<u32>,
    ) -> Option<Vec<u8>> {
        let plans = containers::require_item_plans().ok()?;
        let after = plans.insert(&self.container, before, &native_stack(item, amount)?)?;
        let original = inventory_image(&before.nbt)?;
        if inventory_image(&after)? == original {
            return None;
        }
        if !require_stored {
            return Some(after);
        }
        let filled = EntitySnapshot {
            state: before.state,
            incarnation: before.incarnation,
            nbt: after,
        };
        // The receiver chooses the slot. A refund or an empty-machine lock
        // additionally needs an exact physical, non-void credit.
        let wanted = u8::try_from(amount).ok()?;
        let single_slot = (0..self.size).any(|slot| {
            plans
                .extract(&self.container, &filled, slot, wanted)
                .is_some_and(|back| {
                    Stack::parse(&back.stack)
                        .is_some_and(|got| got.count == amount && got.same_item(item))
                        && inventory_image(&back.entity).is_some_and(|nbt| nbt == original)
                })
        });
        (single_slot
            || split_slots.is_some_and(|physical| {
                split_machine_inverse(
                    &original,
                    &filled,
                    item,
                    wanted,
                    physical,
                    |image, slot, count| plans.extract(&self.container, image, slot, count),
                )
                .is_some()
            }))
        .then_some(filled.nbt)
    }

    /// The live sided handle adds one synthetic ingress slot. It must never
    /// be counted as a physical source during a guarded inverse.
    pub(crate) fn matches_guarded_machine_slots(&self, physical: u32) -> bool {
        matches!(physical, 27 | 45 | 54) && self.size == physical + 1
    }

    pub(crate) fn matches_guarded_machine_snapshot(
        &self,
        before: &EntitySnapshot,
        physical: u32,
    ) -> bool {
        self.state == before.state && self.matches_guarded_machine_slots(physical)
    }

    /// Quote one ordinary local Grid gesture against the actual provider. The
    /// live sided handler establishes admission; its pure owner plan can
    /// then price the *whole* bounded prefix against one prospective image.
    /// A positive live admission without an exact owner plan aborts instead
    /// of making a lower-priority bank pay for it.
    fn catalogue_prefix(
        &self,
        api: Runtime,
        before: &EntitySnapshot,
        policy: &External,
        item: &Stack,
        amount: u32,
        insert: bool,
    ) -> Option<Option<CataloguePlan>> {
        if before.state != self.state {
            return None;
        }
        if !policy.permits_item(item, insert) {
            return Some(None);
        }
        let one = native_stack(item, 1)?;
        let max = api.stacks.info(&one)?.max_count;
        if amount == 0 || amount > max {
            return None;
        }
        if insert {
            return self.catalogue_credit(before, item, amount, &one);
        }
        self.catalogue_debit(before, policy, item, amount)
    }

    fn catalogue_credit(
        &self,
        before: &EntitySnapshot,
        item: &Stack,
        amount: u32,
        one: &[u8],
    ) -> Option<Option<CataloguePlan>> {
        let rest = self.container.insert_stacked(one, true)?;
        if !rest.is_empty() {
            let rest = Stack::parse(&rest)?;
            return (rest.count == 1 && rest.same_item(item)).then_some(None);
        }
        let plans = containers::require_item_plans().ok()?;
        let (count, replacement) = containers::OfferAdmission::Prefix.plan(amount, |count| {
            plans.insert(&self.container, before, &native_stack(item, count)?)
        })?;
        if !changed_image(&before.nbt, &replacement) {
            return None;
        }
        // The registered plan reports acceptance, not automatically retained
        // stock. Limit this ordinary credit to an exact retained amount.
        // For opaque owners use the already deployed exact inverse proof.
        let retained = match ordinary_credit(&before.nbt, &replacement, item)? {
            Some(retained) => retained == u64::from(count),
            None => self
                .propose_items(before, item, count, true)
                .is_some_and(|proved| {
                    inventory_image(&proved)
                        .zip(inventory_image(&replacement))
                        .is_some_and(|(proved, result)| proved == result)
                }),
        };
        if !retained {
            return None;
        }
        Some(Some((
            Moved {
                accepted: count,
                stored: count,
            },
            replacement,
        )))
    }

    fn catalogue_debit(
        &self,
        before: &EntitySnapshot,
        policy: &External,
        item: &Stack,
        amount: u32,
    ) -> Option<Option<CataloguePlan>> {
        let mut staged = before.clone();
        let mut remaining = amount;
        for slot in 0..self.size {
            if remaining == 0 {
                break;
            }
            let Some(sample) = self.sample(slot)? else {
                continue;
            };
            if !sample.same_item(item) || !policy.permits_item(&sample, false) {
                continue;
            }
            let Some(raw) = self.container.extract(slot, 1, true) else {
                continue;
            };
            let probe = Stack::parse(&raw)?;
            if probe.count != 1 || !probe.same_item(item) {
                return None;
            }
            let limit = u8::try_from(remaining.min(sample.count)).ok()?;
            let quote = containers::require_item_plans().ok()?.extract(
                &self.container,
                &staged,
                slot,
                limit,
            )?;
            let paid = Stack::parse(&quote.stack)?;
            if !paid.same_item(item)
                || paid.count > u32::from(limit)
                || !changed_image(&staged.nbt, &quote.entity)
            {
                return None;
            }
            remaining = remaining.checked_sub(paid.count)?;
            staged.nbt = quote.entity;
        }
        let count = amount - remaining;
        if count == 0 {
            return Some(None);
        }
        if !changed_image(&before.nbt, &staged.nbt) {
            return None;
        }
        if let Some(actual) = ordinary_credit(&staged.nbt, &before.nbt, item)?
            && actual != u64::from(count)
        {
            return None;
        }
        Some(Some((
            Moved {
                accepted: count,
                stored: count,
            },
            staged.nbt,
        )))
    }

    /// The same live, sided provider used by the Grid. An outer None is
    /// refusal or stale admission; Some(None) is a genuine empty match.
    /// Never turn a positive preview without its exact plan into fallback.
    pub fn first_exact_debit(
        &self,
        policy: &External,
        want: &Stack,
    ) -> Option<Option<ExactDebit<'w>>> {
        if !policy.permits_item(want, false) {
            return Some(None);
        }
        for slot in 0..self.size {
            let Some(raw) = self.container.stack(slot) else {
                continue;
            };
            let sample = Stack::parse(&raw)?;
            if !want.same_item(&sample) {
                continue;
            }
            let raw = self.container.extract(slot, 1, true)?;
            let offered = Stack::parse(&raw)?;
            if offered.count != 1 || !offered.same_item(want) {
                return None;
            }
            let (item, moved, change) = self.plan(slot, policy, want, 1, false, false)?;
            if moved != 1 || !item.same_item(&offered) {
                return None;
            }
            return Some(Some((item, change)));
        }
        Some(None)
    }

    pub fn plan(
        &self,
        slot: u32,
        policy: &External,
        want: &Stack,
        remaining: u32,
        insert: bool,
        fuzzy: bool,
    ) -> Option<(Stack, u32, Change<'w>)> {
        let provider = self.world.entity_snapshot(self.endpoint.pos);
        let expected = self.container.stack(slot).unwrap_or_default();
        let (item, moved) = if insert {
            if !policy.permits_item(want, true) {
                return None;
            }
            let rest = self
                .container
                .insert(slot, &native_stack(want, remaining)?, true)?;
            let left = if rest.is_empty() {
                0
            } else {
                Stack::parse(&rest).filter(|s| s.same_item(want))?.count
            };
            (want.clone(), remaining.checked_sub(left)?)
        } else {
            let sample = Stack::parse(&expected)?;
            if !policy.permits_item(&sample, false)
                || !transfer::matches_filter(want, &sample, fuzzy)
            {
                return None;
            }
            let item = self
                .container
                .extract(slot, remaining, true)
                .and_then(|raw| Stack::parse(&raw))?;
            if !item.same_item(&sample) || item.count > remaining {
                return None;
            }
            let count = item.count;
            (item, count)
        };
        if moved == 0 {
            return None;
        }
        let raw = native_stack(&item, moved)?;
        // A modded inventory owns its slot layout. Its pure plan supplies the
        // replacement image, never fall back to a live transfer.
        let edit = if let Some(before) = provider {
            let plans = containers::require_item_plans().ok()?;
            let replacement = if insert {
                plans.insert(&self.container, &before, &raw)?
            } else {
                let change =
                    plans.extract(&self.container, &before, slot, u8::try_from(moved).ok()?)?;
                let taken = Stack::parse(&change.stack)?;
                if !taken.same_item(&item) || taken.count != moved {
                    return None;
                }
                change.entity
            };
            Change::Entity {
                site: self.endpoint.pos,
                before,
                replacement,
            }
        } else {
            Change::Slot {
                endpoint: self.endpoint,
                container: self.container,
                slot,
                state: self.state,
                expected,
                raw,
                insert,
            }
        };
        Some((item, moved, edit))
    }
}

/// A newly placed inventory may omit its empty conventional item list until
/// its first insertion. That serializer normalization is not a material
/// change; all actual slots and every other owner field still compare exactly.
fn inventory_image(raw: &[u8]) -> Option<crate::settings::Compound> {
    let mut image: crate::settings::Compound = fastnbt::from_bytes(raw).ok()?;
    if matches!(image.get("Items"), Some(fastnbt::Value::List(list)) if list.is_empty()) {
        image.remove("Items");
    }
    Some(image)
}

/// Exact released default physical layouts, never inferred from an arbitrary
/// owner or a live inventory which happens to have a matching number of slots.
/// A Chest must be a single physical cell; the paired journal is separate.
pub(crate) fn guarded_machine_slots(state: &str) -> Option<u32> {
    let id = state.split('[').next()?;
    match id {
        "sophisticatedstorage:barrel" => Some(27),
        "sophisticatedstorage:copper_barrel" => Some(45),
        "sophisticatedstorage:copper_chest" | "sophisticatedstorage:iron_chest" => {
            let (_, properties) = state.split_once('[')?;
            let mut types = properties.strip_suffix(']')?.split(',').filter_map(|prop| {
                let (key, value) = prop.split_once('=')?;
                (key == "type").then_some(value)
            });
            if types.next() != Some("single") || types.next().is_some() {
                return None;
            }
            Some(if id == "sophisticatedstorage:copper_chest" {
                45
            } else {
                54
            })
        }
        _ => None,
    }
}

/// New non-wood split grants are limited to an ordinary upgrade-free bank
/// or its one exact Tier 1 Stack Downgrade wrapper. The existing owner pure
/// plans still reject unsupported/linked/packed layouts and must restore
/// every owner field and exact paid item.
fn ordinary_split_profile(raw: &[u8]) -> bool {
    fastnbt::from_bytes::<crate::settings::Compound>(raw).is_ok_and(|image| {
        match image.get("UpgradeItems") {
            None => true,
            Some(fastnbt::Value::List(upgrades)) => match upgrades.as_slice() {
                [] => true,
                [fastnbt::Value::Compound(upgrade)] => {
                    upgrade.get("Slot") == Some(&fastnbt::Value::Byte(0))
                        && upgrade.get("count") == Some(&fastnbt::Value::Int(1))
                        && matches!(
                            upgrade.get("id"),
                            Some(fastnbt::Value::String(id))
                                if id == "sophisticatedstorage:stack_downgrade_tier_1"
                        )
                }
                _ => false,
            },
            _ => false,
        }
    })
}

/// This inverse is only for the bounded exact ordinary 27-, 45- or 54-slot
/// Storage machine route after its full pure insertion already succeeded. A partial
/// quote only changes the private candidate; exact restoration of the whole
/// original image and every requested item is required before payment.
fn split_machine_inverse(
    original: &crate::settings::Compound,
    filled: &EntitySnapshot,
    item: &Stack,
    wanted: u8,
    physical_slots: u32,
    mut extract: impl FnMut(&EntitySnapshot, u32, u8) -> Option<containers::ExtractedItem>,
) -> Option<()> {
    if !(2..=16).contains(&wanted) || !matches!(physical_slots, 27 | 45 | 54) {
        return None;
    }
    let mut staged = filled.clone();
    let mut remaining = wanted;
    for slot in 0..physical_slots {
        let Some(back) = extract(&staged, slot, remaining) else {
            continue;
        };
        let got = Stack::parse(&back.stack)?;
        if !got.same_item(item) {
            // An unrelated earlier recipe row was only simulated, not paid.
            continue;
        }
        let count = u8::try_from(got.count).ok()?;
        if count == 0 || count > remaining || !changed_image(&staged.nbt, &back.entity) {
            return None;
        }
        staged.nbt = back.entity;
        remaining -= count;
        if remaining == 0 {
            return (inventory_image(&staged.nbt)? == *original).then_some(());
        }
    }
    None
}

/// An owner with ordinary saved slots can prove retention even when its
/// output side refuses to take the inserted stack. Ignore slot addresses,
/// but never treat another item or component patch as the paid variant.
fn inventory_count(image: &crate::settings::Compound, sample: &Stack) -> Option<u64> {
    let Some(items) = image.get("Items") else {
        return Some(0);
    };
    let fastnbt::Value::List(items) = items else {
        return None;
    };
    let mut count = 0u64;
    for raw in items {
        let fastnbt::Value::Compound(raw) = raw else {
            return None;
        };
        let mut fields = raw.clone();
        if !matches!(fields.remove("Slot"), Some(fastnbt::Value::Byte(_))) {
            return None;
        }
        let item = Stack::parse(&fastnbt::to_bytes(&fields).ok()?)?;
        if item.same_item(sample) {
            count = count.checked_add(u64::from(item.count))?;
        }
    }
    Some(count)
}

/// An ordinary persisted slot owner proves material credit independently of
/// its reported acceptance. Slot addresses may change; other exact component
/// variants and all non-inventory fields must not. Unknown schemas use the
/// existing inverse proof instead of interpreting their opaque state.
fn ordinary_credit(before: &[u8], after: &[u8], item: &Stack) -> Option<Option<u64>> {
    fn split(raw: &[u8]) -> Option<(crate::settings::Compound, Vec<Stack>, bool)> {
        let mut root: crate::settings::Compound = fastnbt::from_bytes(raw).ok()?;
        let Some(items) = root.remove("Items") else {
            return Some((root, Vec::new(), false));
        };
        let fastnbt::Value::List(items) = items else {
            return None;
        };
        let mut seen = std::collections::HashSet::new();
        let mut stacks = Vec::new();
        for raw in items {
            let fastnbt::Value::Compound(mut fields) = raw else {
                return None;
            };
            let Some(fastnbt::Value::Byte(slot)) = fields.remove("Slot") else {
                return None;
            };
            if !seen.insert(slot) {
                return None;
            }
            stacks.push(Stack::parse(&fastnbt::to_bytes(&fields).ok()?)?);
        }
        Some((root, stacks, true))
    }

    let (original, before, had_slots) = split(before)?;
    let (replacement, after, has_slots) = split(after)?;
    if !(had_slots || has_slots) {
        return Some(None);
    }
    // A conventional list with changed non-slot owner state is not a
    // complete exact credit/debit proof. Fail closed rather than treating
    // that material change as an unknown schema.
    if original != replacement {
        return None;
    }
    let counts = |stacks: Vec<Stack>| {
        crate::stack::aggregate_counts(stacks.into_iter().map(|stack| {
            let count = u64::from(stack.count);
            (stack, count)
        }))
    };
    let before = counts(before);
    let after = counts(after);
    let quantity = |stocks: &[crate::stack::Request], wanted: &Stack| {
        stocks
            .iter()
            .find(|entry| entry.sample.same_item(wanted))
            .map_or(0, |entry| entry.total)
    };
    if before
        .iter()
        .chain(&after)
        .filter(|entry| !entry.sample.same_item(item))
        .any(|entry| quantity(&before, &entry.sample) != quantity(&after, &entry.sample))
    {
        return None;
    }
    quantity(&after, item)
        .checked_sub(quantity(&before, item))
        .map(Some)
}

#[derive(PartialEq, Eq)]
enum RouteScope {
    Local,
    LocalCatalogue,
    Foreign,
}

/// Visit the same ordered providers for a catalogue gesture and a Grid refill.
/// Re-plan after each accepted part. A failed compare stops the gesture.
pub(super) struct Route<'a, 'w> {
    pub api: Runtime,
    pub world: World<'w>,
    pub actor: &'a str,
    pub skip: Option<Pos>,
    pub providers: &'a [Provider<'a>],
    pub insert: bool,
}

impl Route<'_, '_> {
    pub fn apply(
        &self,
        item: &Stack,
        remaining: u32,
        commit: impl FnMut(Change<'_>, Moved, u32) -> Option<()>,
    ) -> Option<()> {
        self.apply_scoped(item, remaining, RouteScope::Local, commit)
    }

    /// The physically selected placed local Grid owns this ordinary user
    /// gesture. Linked, wireless and matrix refill callers keep their
    /// existing negotiated transaction paths.
    pub(super) fn apply_catalogue(
        &self,
        item: &Stack,
        remaining: u32,
        commit: impl FnMut(Change<'_>, Moved, u32) -> Option<()>,
    ) -> Option<()> {
        self.apply_scoped(item, remaining, RouteScope::LocalCatalogue, commit)
    }

    pub fn apply_foreign(
        &self,
        item: &Stack,
        remaining: u32,
        commit: impl FnMut(Change<'_>, Moved, u32) -> Option<()>,
    ) -> Option<()> {
        self.apply_scoped(item, remaining, RouteScope::Foreign, commit)
    }

    fn apply_scoped(
        &self,
        item: &Stack,
        mut remaining: u32,
        scope: RouteScope,
        mut commit: impl FnMut(Change<'_>, Moved, u32) -> Option<()>,
    ) -> Option<()> {
        for provider in self.providers {
            if remaining == 0 {
                break;
            }
            match provider {
                Provider::Digital(target) => {
                    let Some((before, replacement, moved)) = target.prepare_move_as(
                        self.world,
                        item,
                        remaining,
                        self.insert,
                        Some(self.actor),
                    ) else {
                        continue;
                    };
                    remaining = remaining.checked_sub(moved.accepted)?;
                    commit(
                        Change::Entity {
                            site: target.site,
                            before,
                            replacement,
                        },
                        moved,
                        remaining,
                    )?;
                }
                Provider::Physical(endpoint, policy) => {
                    if Some(endpoint.pos) == self.skip {
                        continue;
                    }
                    let slots = if scope == RouteScope::Foreign {
                        if let Some(before) = self.world.entity_snapshot(endpoint.pos) {
                            remaining = self.apply_snapshot(
                                *endpoint,
                                policy,
                                before,
                                item,
                                remaining,
                                &mut commit,
                            )?;
                            continue;
                        }
                        foreign_native(self.api, self.world, *endpoint)
                    } else {
                        ExternalSlots::open(self.api, self.world, *endpoint)
                    };
                    let Some(slots) = slots else { continue };
                    if scope == RouteScope::LocalCatalogue
                        && let Some(before) = self.world.entity_snapshot(endpoint.pos)
                        && containers::require_snapshot_item_plans()
                            .ok()
                            .and_then(|plans| {
                                plans.view(snapshot_cell(self.world, *endpoint, &before))
                            })
                            .is_some()
                    {
                        remaining = self.apply_registered_catalogue(
                            &slots,
                            before,
                            policy,
                            item,
                            remaining,
                            &mut commit,
                        )?;
                        continue;
                    }
                    // Complete occupied stacks before allocating an empty slot.
                    for empty in [false, true] {
                        if empty && !self.insert {
                            break;
                        }
                        for slot in 0..slots.size {
                            if remaining == 0 {
                                return Some(());
                            }
                            if self.insert && slots.container.stack(slot).is_none() != empty {
                                continue;
                            }
                            let Some((_, count, change)) =
                                slots.plan(slot, policy, item, remaining, self.insert, false)
                            else {
                                continue;
                            };
                            remaining = remaining.checked_sub(count)?;
                            commit(
                                change,
                                Moved {
                                    accepted: count,
                                    stored: count,
                                },
                                remaining,
                            )?;
                        }
                    }
                }
            }
        }
        Some(())
    }

    fn apply_registered_catalogue(
        &self,
        slots: &ExternalSlots<'_>,
        before: EntitySnapshot,
        policy: &External,
        item: &Stack,
        mut remaining: u32,
        commit: &mut impl FnMut(Change<'_>, Moved, u32) -> Option<()>,
    ) -> Option<u32> {
        if let Some((moved, replacement)) =
            slots.catalogue_prefix(self.api, &before, policy, item, remaining, self.insert)?
        {
            remaining = remaining.checked_sub(moved.accepted)?;
            commit(
                Change::Entity {
                    site: slots.endpoint.pos,
                    before,
                    replacement,
                },
                moved,
                remaining,
            )?;
        }
        // Only a genuine empty/partial owner quote permits us to visit
        // the next provider in the same ordering.
        Some(remaining)
    }

    fn apply_snapshot(
        &self,
        endpoint: Endpoint,
        policy: &External,
        before: EntitySnapshot,
        item: &Stack,
        mut remaining: u32,
        commit: &mut impl FnMut(Change<'_>, Moved, u32) -> Option<()>,
    ) -> Option<u32> {
        let Ok(plans) = containers::require_snapshot_item_plans() else {
            return Some(remaining);
        };
        if !policy.permits_item(item, self.insert) {
            return Some(remaining);
        }
        if self.insert {
            if policy.can_insert
                && let Some((count, replacement)) =
                    containers::OfferAdmission::Prefix.plan(remaining, |quantity| {
                        plans
                            .insert(
                                snapshot_cell(self.world, endpoint, &before),
                                &native_stack(item, quantity)?,
                            )
                            .filter(|after| changed_image(&before.nbt, after))
                    })
            {
                remaining -= count;
                commit(
                    Change::Entity {
                        site: endpoint.pos,
                        before,
                        replacement,
                    },
                    Moved {
                        accepted: count,
                        stored: count,
                    },
                    remaining,
                )?;
            }
        } else if policy.can_extract
            && let Some(view) = plans.view(snapshot_cell(self.world, endpoint, &before))
        {
            for (slot, raw) in view.occupied {
                if remaining == 0 {
                    break;
                }
                let offered = Stack::parse(&raw)?;
                if !offered.same_item(item) {
                    continue;
                }
                let current = self.world.entity_snapshot(endpoint.pos)?;
                if current.incarnation != before.incarnation || current.state != before.state {
                    return None;
                }
                let take = u8::try_from(remaining.min(offered.count)).ok()?;
                let Some(quote) =
                    plans.extract(snapshot_cell(self.world, endpoint, &current), slot, take)
                else {
                    continue;
                };
                let paid = Stack::parse(&quote.stack)?;
                if !paid.same_item(item)
                    || paid.count > u32::from(take)
                    || !changed_image(&current.nbt, &quote.entity)
                {
                    return None;
                }
                remaining -= paid.count;
                commit(
                    Change::Entity {
                        site: endpoint.pos,
                        before: current,
                        replacement: quote.entity,
                    },
                    Moved {
                        accepted: paid.count,
                        stored: paid.count,
                    },
                    remaining,
                )?;
            }
        }
        Some(remaining)
    }
}

fn snapshot_cell<'a>(
    world: World<'a>,
    endpoint: Endpoint,
    before: &'a EntitySnapshot,
) -> containers::ItemSnapshotCell<'a> {
    containers::ItemSnapshotCell {
        world,
        position: endpoint.pos,
        face: endpoint.face,
        before,
    }
}

fn foreign_native<'w>(
    api: Runtime,
    world: World<'w>,
    endpoint: Endpoint,
) -> Option<ExternalSlots<'w>> {
    let mut state = [UNLOADED_STATE];
    if !world.read(&[endpoint.pos], &mut state)
        || !api
            .content
            .describe_state(state[0])?
            .starts_with("minecraft:")
    {
        return None;
    }
    ExternalSlots::open_readonly(api, world, endpoint)
}

pub(super) fn foreign_stock(
    api: Runtime,
    world: World<'_>,
    endpoint: Endpoint,
    policy: &External,
    visit: impl FnMut(&Stack) -> Option<()>,
) -> Option<()> {
    foreign_stock_view(api, world, endpoint, policy, visit).map(drop)
}

/// A redstone threshold cannot interpret an unavailable provider as zero.
/// Keep the forgiving catalogue view separate from a complete measurement.
pub(super) fn foreign_stock_complete(
    api: Runtime,
    world: World<'_>,
    endpoint: Endpoint,
    policy: &External,
    visit: impl FnMut(&Stack) -> Option<()>,
) -> Option<()> {
    foreign_stock_view(api, world, endpoint, policy, visit)?.then_some(())
}

fn foreign_stock_view(
    api: Runtime,
    world: World<'_>,
    endpoint: Endpoint,
    _policy: &External,
    mut visit: impl FnMut(&Stack) -> Option<()>,
) -> Option<bool> {
    // External policy gates operations, not visible retained stock.
    if let Some(before) = world.entity_snapshot(endpoint.pos) {
        if let Some(rows) = containers::require_snapshot_item_plans()
            .ok()
            .and_then(|plans| plans.view(snapshot_cell(world, endpoint, &before)))
        {
            for (_, raw) in rows.occupied {
                let item = Stack::parse(&raw)?;
                visit(&item)?;
            }
            return Some(true);
        }
    } else if let Some(native) = foreign_native(api, world, endpoint) {
        for slot in 0..native.size {
            if let Some(item) = native.sample(slot)? {
                visit(&item)?;
            }
        }
        return Some(true);
    }
    Some(false)
}

#[cfg(test)]
mod machine_split_tests {
    use super::*;

    #[test]
    fn split_machine_inverse_requires_exact_parts() -> Result<(), &'static str> {
        check_split().ok_or("invalid test image")
    }

    fn check_split() -> Option<()> {
        fn image(a: u8, b: u8, decoy: bool) -> Option<Vec<u8>> {
            use crate::settings::Compound;
            use fastnbt::Value;
            let mut items = Vec::new();
            for (slot, id, count) in [
                (0i8, "minecraft:gold_nugget", u8::from(decoy)),
                (1i8, "minecraft:amethyst_shard", a),
                (2i8, "minecraft:amethyst_shard", b),
            ] {
                if count != 0 {
                    items.push(Value::Compound(Compound::from([
                        ("Slot".into(), Value::Byte(slot)),
                        ("id".into(), Value::String(id.into())),
                        ("count".into(), Value::Int(i32::from(count))),
                    ])));
                }
            }
            fastnbt::to_bytes(&Compound::from([("Items".into(), Value::List(items))])).ok()
        }

        let item = Stack::of("minecraft:amethyst_shard")?;
        let other = Stack::of("minecraft:gold_nugget")?;
        let original = inventory_image(&image(0, 0, true)?)?;
        let filled = EntitySnapshot {
            state: 1,
            incarnation: 1,
            nbt: image(8, 2, true)?,
        };
        let quote = |candidate: &EntitySnapshot, slot, count| {
            let (actual, variant, after) = match slot {
                0 if count == 10 && candidate.nbt == filled.nbt => (1, &other, image(8, 2, false)?),
                1 if count == 10 && candidate.nbt == filled.nbt => (8, &item, image(0, 2, true)?),
                2 if count == 2
                    && inventory_image(&candidate.nbt)?
                        == inventory_image(&image(0, 2, true)?)? =>
                {
                    (2, &item, image(0, 0, true)?)
                }
                _ => return None,
            };
            Some(containers::ExtractedItem {
                stack: variant.with_count(actual)?,
                entity: after,
            })
        };
        assert!(split_machine_inverse(&original, &filled, &item, 10, 27, quote).is_some());
        assert!(
            split_machine_inverse(
                &original,
                &filled,
                &item,
                10,
                27,
                |candidate, slot, count| {
                    if slot == 2 {
                        None
                    } else {
                        quote(candidate, slot, count)
                    }
                }
            )
            .is_none()
        );
        assert!(
            split_machine_inverse(
                &original,
                &filled,
                &item,
                10,
                27,
                |candidate, slot, count| {
                    let mut back = quote(candidate, slot, count)?;
                    if slot == 2 {
                        back.stack = other.with_count(2)?;
                    }
                    Some(back)
                }
            )
            .is_none()
        );
        assert!(
            split_machine_inverse(
                &original,
                &filled,
                &item,
                10,
                27,
                |candidate, slot, count| {
                    let mut back = quote(candidate, slot, count)?;
                    if slot == 2 {
                        back.entity = image(0, 0, false)?;
                    }
                    Some(back)
                }
            )
            .is_none()
        );
        assert!(
            split_machine_inverse(
                &original,
                &filled,
                &item,
                10,
                27,
                |candidate, slot, count| {
                    let mut back = quote(candidate, slot, count)?;
                    if slot == 2 {
                        back.entity = candidate.nbt.clone();
                    }
                    Some(back)
                }
            )
            .is_none()
        );
        let mut called = false;
        assert!(
            split_machine_inverse(&original, &filled, &item, 17, 27, |_, _, _| {
                called = true;
                None
            })
            .is_none()
        );
        assert!(!called);
        Some(())
    }

    #[test]
    fn exact_guarded_barrel_profiles_and_copper_tail() -> Result<(), &'static str> {
        assert_eq!(
            guarded_machine_slots("sophisticatedstorage:barrel[facing=north]"),
            Some(27)
        );
        assert_eq!(
            guarded_machine_slots("sophisticatedstorage:copper_barrel[facing=east]"),
            Some(45)
        );
        assert_eq!(
            guarded_machine_slots("sophisticatedstorage:copper_chest[facing=east,type=single]"),
            Some(45)
        );
        assert_eq!(
            guarded_machine_slots("sophisticatedstorage:iron_chest[type=single,facing=north]"),
            Some(54)
        );
        for outside in [
            "minecraft:barrel",
            "sophisticatedstorage:iron_barrel",
            "sophisticatedstorage:limited_copper_barrel_1",
            "sophisticatedstorage:copper_chest",
            "sophisticatedstorage:copper_chest[type=left]",
            "sophisticatedstorage:iron_chest[type=right]",
            "sophisticatedstorage:iron_chest[type=single,type=left]",
        ] {
            assert_eq!(guarded_machine_slots(outside), None);
        }
        ordinary_tail_inverse(45).ok_or("invalid Copper test image")?;
        ordinary_tail_inverse(54).ok_or("invalid Iron test image")
    }

    fn ordinary_tail_inverse(physical: u32) -> Option<()> {
        use crate::settings::Compound;
        use fastnbt::Value;

        let profile = |id: &str, slot: i8, count: i32| {
            fastnbt::to_bytes(&Compound::from([(
                "UpgradeItems".into(),
                Value::List(vec![Value::Compound(Compound::from([
                    ("id".into(), Value::String(id.into())),
                    ("Slot".into(), Value::Byte(slot)),
                    ("count".into(), Value::Int(count)),
                ]))]),
            )]))
            .ok()
        };
        assert!(ordinary_split_profile(
            &fastnbt::to_bytes(&Compound::new()).ok()?
        ));
        let downgrade = "sophisticatedstorage:stack_downgrade_tier_1";
        assert!(ordinary_split_profile(&profile(downgrade, 0, 1)?));
        assert!(!ordinary_split_profile(&profile(downgrade, 1, 1)?));
        assert!(!ordinary_split_profile(&profile(downgrade, 0, 2)?));
        assert!(!ordinary_split_profile(&profile(
            "sophisticatedstorage:void_upgrade",
            0,
            1
        )?));

        let first = i8::try_from(physical.checked_sub(2)?).ok()?;
        let last = first.checked_add(1)?;
        let image = |a: i32, b: i32| {
            let items = [
                (0, "minecraft:gold_nugget", 1),
                (first, "minecraft:amethyst_shard", a),
                (last, "minecraft:amethyst_shard", b),
            ]
            .into_iter()
            .filter(|&(_, _, count)| count > 0)
            .map(|(slot, id, count)| {
                Value::Compound(Compound::from([
                    ("Slot".into(), Value::Byte(slot)),
                    ("id".into(), Value::String(id.into())),
                    ("count".into(), Value::Int(count)),
                ]))
            })
            .collect();
            fastnbt::to_bytes(&Compound::from([("Items".into(), Value::List(items))])).ok()
        };
        let item = Stack::of("minecraft:amethyst_shard")?;
        let original = inventory_image(&image(0, 0)?)?;
        let filled = EntitySnapshot {
            state: 1,
            incarnation: 1,
            nbt: image(8, 2)?,
        };
        let quote = |candidate: &EntitySnapshot, slot, count| {
            let (paid, after) = match slot {
                slot if slot == physical - 2 && count == 10 && candidate.nbt == filled.nbt => {
                    (8, image(0, 2)?)
                }
                slot if slot == physical - 1
                    && count == 2
                    && inventory_image(&candidate.nbt)? == inventory_image(&image(0, 2)?)? =>
                {
                    (2, image(0, 0)?)
                }
                _ => return None,
            };
            Some(containers::ExtractedItem {
                stack: item.with_count(paid)?,
                entity: after,
            })
        };
        assert!(split_machine_inverse(&original, &filled, &item, 10, physical, quote).is_some());
        assert!(split_machine_inverse(&original, &filled, &item, 10, 27, quote).is_none());
        let mut ingress_seen = false;
        assert!(
            split_machine_inverse(
                &original,
                &filled,
                &item,
                10,
                physical,
                |candidate, slot, count| {
                    ingress_seen |= slot >= physical;
                    if slot == physical - 1 {
                        None
                    } else {
                        quote(candidate, slot, count)
                    }
                }
            )
            .is_none()
        );
        assert!(!ingress_seen);
        Some(())
    }
}
