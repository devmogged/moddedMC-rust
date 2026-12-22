//! A registered sided inventory supplies its complete, side-effect-free
//! after-image. Do not mistake a virtual output slot for a vanilla slot.
use super::{Endpoint, Entry, Live, Stack};
use moddedmc_api::{Pos, containers, content::EntitySnapshot, multi_entity_cas::Participant};
type Compound = std::collections::HashMap<String, fastnbt::Value>;

pub(super) struct Edit {
    position: Pos,
    before: EntitySnapshot,
    replacement: Vec<u8>,
}

impl Edit {
    fn new(position: Pos, before: EntitySnapshot, replacement: Vec<u8>) -> Option<Self> {
        let stored: Compound = fastnbt::from_bytes(&before.nbt).ok()?;
        let staged: Compound = fastnbt::from_bytes(&replacement).ok()?;
        (stored != staged).then_some(Self {
            position,
            before,
            replacement,
        })
    }

    pub(super) fn at(&self) -> Participant<'_> {
        Participant {
            position: self.position,
            expected: &self.before,
            replacement: &self.replacement,
        }
    }
}

pub(super) fn take(
    store: &Live<'_>,
    entry: &Entry<'_>,
    before: EntitySnapshot,
    count: u32,
) -> Option<(Edit, Stack)> {
    take_slot(
        store,
        entry.endpoint,
        entry.slot,
        &entry.item,
        before,
        count,
    )
}

pub(super) fn take_slot(
    store: &Live<'_>,
    endpoint: Endpoint,
    slot: u32,
    item: &Stack,
    before: EntitySnapshot,
    count: u32,
) -> Option<(Edit, Stack)> {
    let target = store.container(endpoint)?;
    let amount = u8::try_from(count.min(99)).ok()?;
    // Reject output-view entries which this actual face will not let us take.
    let probe = Stack::parse(&target.extract(slot, 1, true)?)?;
    if probe.count != 1 || !probe.same_item(item) {
        return None;
    }
    let plan = containers::require_item_plans()
        .ok()?
        .extract(&target, &before, slot, amount)?;
    let paid = Stack::parse(&plan.stack)?;
    if !paid.same_item(item) || paid.count > u32::from(amount) {
        return None;
    }
    Some((Edit::new(endpoint.target, before, plan.entity)?, paid))
}

pub(super) fn put(
    target: &containers::Container<'_>,
    position: Pos,
    before: EntitySnapshot,
    item: &Stack,
    count: u32,
) -> Option<(Edit, u32)> {
    if count == 0 {
        return None;
    }
    let plans = containers::require_item_plans().ok()?;
    // The live item handler supplies the sided admission check. It may expose
    // an older single-item simulation even though its pure plan can pay more.
    if !target
        .insert_stacked(&item.with_count(1)?, true)?
        .is_empty()
    {
        return None;
    }
    let quote = |count| plans.insert(target, &before, &item.with_count(count)?);
    let count = count.min(99);
    let (replacement, accepted) = if let Some(full) = quote(count) {
        (full, count)
    } else {
        // Whole offers may be refused at capacity. Choose the largest exact
        // funded prefix without mutating the provider during the search.
        let (mut low, mut high) = (1, count);
        let mut replacement = quote(low)?;
        while high - low > 1 {
            let mid = low + (high - low) / 2;
            if let Some(next) = quote(mid) {
                replacement = next;
                low = mid;
            } else {
                high = mid;
            }
        }
        (replacement, low)
    };
    // No public retained stock for an unchanged/fully voided result in this
    // path. Leave the player's matched source untouched instead.
    Some((Edit::new(position, before, replacement)?, accepted))
}
