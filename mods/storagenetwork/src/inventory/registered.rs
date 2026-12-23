//! A registered sided inventory supplies its complete, side-effect-free
//! after-image. Do not mistake a virtual output slot for a vanilla slot.
use super::{Endpoint, Entry, Live, Stack};
use moddedmc_api::{
    Pos, containers,
    content::{EntitySnapshot, World},
    multi_entity_cas::Participant,
};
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
    let (accepted, replacement) = crate::release_admission::LINK_DELIVERY
        .plan(count.min(99), |count| {
            plans.insert(target, &before, &item.with_count(count)?)
        })?;
    // No public retained stock for an unchanged/fully voided result in this
    // path. Leave the player's matched source untouched instead.
    Some((Edit::new(position, before, replacement)?, accepted))
}

/// A portable cross-dimension request may inspect only the provider's explicit
/// pure snapshot opt-in, not the far world's tick-bound live item handler.
pub(crate) fn view_snapshot(
    world: World<'_>,
    endpoint: Endpoint,
) -> Option<containers::ItemSnapshotView> {
    let before = world.entity_snapshot(endpoint.target)?;
    containers::require_snapshot_item_plans()
        .ok()?
        .view(snapshot_cell(world, endpoint, &before))
}

fn snapshot_cell<'a>(
    world: World<'a>,
    endpoint: Endpoint,
    before: &'a EntitySnapshot,
) -> containers::ItemSnapshotCell<'a> {
    containers::ItemSnapshotCell {
        world,
        position: endpoint.target,
        face: endpoint.face,
        before,
    }
}

pub(super) fn take_snapshot(
    world: World<'_>,
    entry: &Entry<'_>,
    before: EntitySnapshot,
    count: u8,
) -> Option<(Edit, Stack)> {
    take_snapshot_slot(
        world,
        entry.endpoint,
        entry.slot,
        &entry.item,
        before,
        count,
    )
}

pub(crate) fn take_snapshot_slot(
    world: World<'_>,
    endpoint: Endpoint,
    slot: u32,
    expected: &Stack,
    before: EntitySnapshot,
    count: u8,
) -> Option<(Edit, Stack)> {
    let paid = containers::require_snapshot_item_plans().ok()?.extract(
        snapshot_cell(world, endpoint, &before),
        slot,
        count,
    )?;
    let item = Stack::parse(&paid.stack)?;
    if !item.same_item(expected) || item.count == 0 || item.count > u32::from(count) {
        return None;
    }
    Some((Edit::new(endpoint.target, before, paid.entity)?, item))
}

pub(crate) fn put_snapshot(
    world: World<'_>,
    endpoint: Endpoint,
    before: EntitySnapshot,
    item: &Stack,
    count: u32,
) -> Option<(Edit, u32)> {
    let plans = containers::require_snapshot_item_plans().ok()?;
    let (accepted, replacement) =
        crate::release_admission::LINK_DELIVERY.plan(count.min(99), |count| {
            plans
                .insert(
                    snapshot_cell(world, endpoint, &before),
                    &item.with_count(count)?,
                )
                .filter(|next| next != &before.nbt)
        })?;
    Some((Edit::new(endpoint.target, before, replacement)?, accepted))
}
