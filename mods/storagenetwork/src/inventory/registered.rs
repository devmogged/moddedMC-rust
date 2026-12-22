//! A registered sided inventory supplies its complete, side-effect-free
//! after-image. Do not mistake a virtual output slot for a vanilla slot.
use super::{Endpoint, Entry, Live, Stack};
use moddedmc_api::{Pos, containers, content::EntitySnapshot, multi_entity_cas::Participant};
type Compound = std::collections::HashMap<String, fastnbt::Value>;

pub(crate) struct Edit {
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

    pub(crate) fn at(&self) -> Participant<'_> {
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

pub(crate) fn take_slot(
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
    let plans = containers::require_item_plans().ok()?;
    let mut staged = before.clone();
    let mut paid = 0u8;
    let mut observed = None;
    // Legacy registered output callbacks can offer just one item per plan,
    // even when one physical stack owns several. Quote subsequent pieces on
    // the already staged NBT; none of these pure plans mutates the provider.
    while paid < amount {
        let Some(step) = plans.extract(&target, &staged, slot, amount - paid) else {
            break;
        };
        let piece = Stack::parse(&step.stack)?;
        let count = u8::try_from(piece.count).ok()?;
        if count == 0 || count > amount - paid || !piece.same_item(item) {
            return None;
        }
        let old: Compound = fastnbt::from_bytes(&staged.nbt).ok()?;
        let next: Compound = fastnbt::from_bytes(&step.entity).ok()?;
        if next == old {
            return None;
        }
        staged.nbt = step.entity;
        paid += count;
        observed.get_or_insert(piece);
    }
    let stack = Stack::parse(&observed?.with_count(u32::from(paid))?)?;
    Some((Edit::new(endpoint.target, before, staged.nbt)?, stack))
}

pub(crate) fn put(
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
