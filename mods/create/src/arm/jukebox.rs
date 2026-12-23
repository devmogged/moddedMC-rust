//! The released top-face Arm point for a native, one-record Jukebox.
use std::sync::OnceLock;

use fastnbt::Value;
use moddedmc_api::{Pos, containers, content::World, multi_entity_cas::Participant};

use super::{Arm, Context, count, paid_hand, with_count};

pub(super) fn matches(state: u32) -> bool {
    static STATES: OnceLock<[Option<u32>; 2]> = OnceLock::new();
    let Some(content) = crate::CONTENT.get() else {
        return false;
    };
    STATES
        .get_or_init(|| {
            [
                content.state("minecraft:jukebox[has_record=false]"),
                content.state("minecraft:jukebox[has_record=true]"),
            ]
        })
        .contains(&Some(state))
        && containers::require_jukebox().is_ok()
}

pub(super) fn offer(world: World<'_>, pos: Pos, item: &Value) -> Option<Vec<u8>> {
    if count(item) <= 0 {
        return None;
    }
    let record = fastnbt::to_bytes(&with_count(item, 1)).ok()?;
    let state = world.block_state(pos)?;
    containers::require_jukebox()
        .ok()?
        .accepts(world, pos, state, &record)
        .then_some(record)
}

pub(super) fn sample(world: World<'_>, pos: Pos) -> Option<Value> {
    let state = world.block_state(pos)?;
    let record = containers::require_jukebox()
        .ok()?
        .record(world, pos, state)?;
    let item = fastnbt::from_bytes::<Value>(&record).ok()?;
    (count(&item) == 1).then_some(item)
}

fn compare(
    setup: &Context<'_>,
    target: Pos,
    before: &[u8],
    after: &[u8],
    expected_hand: Option<&Value>,
    next: &Arm,
) -> bool {
    let world = setup.world;
    let (Some(state), Some((snapshot, replacement)), Ok(api)) = (
        world.block_state(target),
        paid_hand(setup, expected_hand, next),
        containers::require_jukebox(),
    ) else {
        return false;
    };
    api.compare(
        world,
        target,
        state,
        before,
        after,
        Participant {
            position: setup.pos,
            expected: &snapshot,
            replacement: &replacement,
        },
    )
}

pub(super) fn put(setup: &Context<'_>, target: Pos, item: &Value, next: &Arm) -> bool {
    offer(setup.world, target, item)
        .is_some_and(|record| compare(setup, target, &[], &record, Some(item), next))
}

pub(super) fn take(setup: &Context<'_>, target: Pos, sample: &Value, next: &Arm) -> bool {
    // Re-use the native image, not a reconstructed item or its approximate ID.
    let world = setup.world;
    let Some(record) = world.block_state(target).and_then(|state| {
        containers::require_jukebox()
            .ok()?
            .record(world, target, state)
    }) else {
        return false;
    };
    fastnbt::from_bytes::<Value>(&record).ok().as_ref() == Some(sample)
        && compare(setup, target, &record, &[], None, next)
}
