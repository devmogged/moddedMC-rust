//! No automatic retries: the server operator explicitly invokes each isolated probe.
use super::{AUDIT, SOURCE, Tag, WATER, pos, read};
use fastnbt::Value;
use moddedmc_api::{
    content::{EntitySnapshot, World},
    fluid_world,
    multi_entity_cas::Participant,
};

const AT: moddedmc_api::Pos = pos(6, 6);
const OIL: &str = "native_fluid_fixture:oil";
const LAVA: &str = "minecraft:lava";

fn policy(image: &EntitySnapshot, fluid: &str) -> Option<bool> {
    let nbt: Tag = fastnbt::from_bytes(&image.nbt).ok()?;
    Some(
        nbt.get("AllowVoid") == Some(&Value::Byte(1))
            && nbt.get("AllowedFluid") == Some(&Value::String(fluid.into()))
            && nbt.get("Stored") == Some(&Value::Int(64_000)),
    )
}

fn image_unchanged(world: World<'_>, at: moddedmc_api::Pos, expected: &EntitySnapshot) -> bool {
    world.entity_snapshot(at).is_some_and(|actual| {
        actual.state == expected.state
            && actual.incarnation == expected.incarnation
            && fastnbt::from_bytes::<Tag>(&actual.nbt)
                .ok()
                .zip(fastnbt::from_bytes::<Tag>(&expected.nbt).ok())
                .is_some_and(|(a, b)| a == b)
    })
}

fn refusals(
    world: World<'_>,
    state: u32,
    first: &EntitySnapshot,
    second: &EntitySnapshot,
    debit: fluid_world::GuardedFluidSourceDebit,
) -> Option<bool> {
    let guards = [(SOURCE, first), (AUDIT, second)];
    let before = (AT, state);
    let mut wrong = second.clone();
    wrong.incarnation = wrong.incarnation.checked_add(1)?;
    let mut wrong_image = second.clone();
    let mut changed: Tag = fastnbt::from_bytes(&second.nbt).ok()?;
    changed.insert("Marker".into(), Value::String("stale witness".into()));
    wrong_image.nbt = fastnbt::to_bytes(&changed).ok()?;
    let unrelated = moddedmc_api::Pos {
        x: AT.x + 200_000,
        ..AT
    };
    let normal = fluid_world::require_mixed_transfer().ok()?;
    let edits = [
        Participant {
            position: SOURCE,
            expected: first,
            replacement: &first.nbt,
        },
        Participant {
            position: AUDIT,
            expected: second,
            replacement: &second.nbt,
        },
    ];
    Some(
        policy(first, WATER)?
            && !normal.compare(world, AT, 1, state, None, WATER, &[], 1000, false, &edits)
            && !debit.drain(world, before, WATER, &[])
            && !debit.drain(world, before, WATER, &[(SOURCE, first), (SOURCE, first)])
            && !debit.drain(world, before, WATER, &[(SOURCE, first), (AUDIT, &wrong)])
            && !debit.drain(
                world,
                before,
                WATER,
                &[(SOURCE, first), (AUDIT, &wrong_image)],
            )
            && !debit.drain(world, (AT, state.wrapping_add(1)), WATER, &guards)
            && !debit.drain(world, before, WATER, &[(AT, first)])
            && !debit.drain(
                world,
                before,
                WATER,
                &[(SOURCE, first), (unrelated, second)],
            )
            && !debit.drain(world, before, LAVA, &guards)
            && read(world, AT) == Some(state)
            && image_unchanged(world, SOURCE, first)
            && image_unchanged(world, AUDIT, second),
    )
}

pub(super) fn run(world: World<'_>, operation: u64) -> Option<bool> {
    let debit = fluid_world::require_guarded_source_debit().ok()?;
    let first = world.entity_snapshot(SOURCE)?;
    let second = world.entity_snapshot(AUDIT)?;
    let state = read(world, AT)?;
    let id = match operation {
        13 => LAVA,
        17 => OIL,
        19 => "native_fluid_fixture:experience",
        _ => WATER,
    };
    let guards = [(SOURCE, &first), (AUDIT, &second)];
    let before = (AT, state);
    if operation == 14 {
        return refusals(world, state, &first, &second, debit);
    }
    if operation == 15 {
        if !policy(&first, WATER)? {
            return Some(false);
        }
        let mut after: Tag = fastnbt::from_bytes(&first.nbt).ok()?;
        after.insert("AllowVoid".into(), Value::Byte(0));
        if !world.compare_entity(SOURCE, &first, &fastnbt::to_bytes(&after).ok()?) {
            return Some(false);
        }
        let stale_refused = !debit.drain(world, before, WATER, &guards);
        let now = world.entity_snapshot(SOURCE)?;
        return Some(
            stale_refused
                && read(world, AT) == Some(state)
                && !policy(&now, WATER)?
                && fastnbt::from_bytes::<Tag>(&now.nbt).ok()? == after
                && image_unchanged(world, AUDIT, &second),
        );
    }
    if matches!(operation, 18 | 19) {
        return Some(
            policy(&first, id)?
                && !debit.drain(world, before, id, &guards)
                && read(world, AT) == Some(state)
                && image_unchanged(world, SOURCE, &first)
                && image_unchanged(world, AUDIT, &second),
        );
    }
    if operation == 16 {
        return Some(!policy(&first, WATER)? && read(world, AT) == Some(state));
    }
    let accepted = policy(&first, id)? && debit.drain(world, before, id, &guards);
    Some(
        accepted
            && read(world, AT) != Some(state)
            && !debit.drain(world, before, id, &guards)
            && image_unchanged(world, SOURCE, &first)
            && image_unchanged(world, AUDIT, &second),
    )
}
