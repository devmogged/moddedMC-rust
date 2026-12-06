//! Owner-scoped, exact energy plans for the existing durable cell transactions.
use moddedmc_api::{
    abi::{self, EnergyWorldV1, Pos, Sink, Str, WorldRef},
    services::energy_world::{Provider, VERSION},
};

pub static ENERGY_WORLD: EnergyWorldV1 = EnergyWorldV1 {
    size: size_of::<EnergyWorldV1>(),
    plan,
};

unsafe extern "C" fn plan(
    raw: WorldRef,
    position: Pos,
    face: u8,
    state: u32,
    incarnation: u64,
    expected: Str,
    amount: i64,
    insert: bool,
    out: Sink,
) -> bool {
    use crate::menu_checkpoint::transfer::block::decode_participant;

    if face >= 6
        || amount <= 0
        || incarnation == 0
        || expected.len == 0
        || expected.len > abi::MAX_BLOCK_ENTITY_BYTES
        || expected.ptr.is_null()
    {
        return false;
    }
    // SAFETY: the caller borrows the world for this call.
    let Some(world) = (unsafe { crate::content::world(raw) }) else {
        return false;
    };
    let Some((observed, identity, nbt)) =
        world.content_entity_snapshot(&crate::content::block_pos(position))
    else {
        return false;
    };
    if observed.as_u32() != state || identity != incarnation {
        return false;
    }
    let check = |replacement| {
        decode_participant(&abi::ContentEntityEdit {
            position,
            state,
            incarnation,
            expected,
            replacement,
        })
    };
    let Some(before) = check(expected) else {
        return false;
    };
    if before.replacement != nbt {
        return false;
    }
    let Some(owner) = crate::content::block_owner(observed.to_block()) else {
        return false;
    };
    let raw = crate::services::lookup(&format!("{owner}:energy_transfer_plan"), VERSION);
    // SAFETY: registered tables have a permanent, readable size header.
    if raw.is_null() || unsafe { raw.cast::<usize>().read() } < size_of::<Provider>() {
        return false;
    }
    // SAFETY: the owner-scoped service name and version identify this table.
    let provider = unsafe { &*raw.cast::<Provider>() };
    let Some(bytes) = plan_replacement(provider, state, face, expected, amount, insert) else {
        return false;
    };
    let replacement = Str::new(&bytes);
    let Some(after) = check(replacement) else {
        return false;
    };
    if before.replacement == after.replacement {
        return false;
    }
    // SAFETY: the caller lends the sink for this synchronous call.
    unsafe { (out.put)(out.ctx, 0, replacement) };
    true
}

fn plan_replacement(
    provider: &Provider,
    state: u32,
    face: u8,
    expected: Str,
    amount: i64,
    insert: bool,
) -> Option<Vec<u8>> {
    let mut plan = crate::containers::PlannedEntity::default();
    let sink = Sink {
        ctx: (&raw mut plan).cast(),
        put: crate::containers::collect_plan,
    };
    // SAFETY: the pure planner borrows the entity image and sink.
    let ok = unsafe { (provider.plan)(state, face, expected, amount, insert, sink) };
    if ok && !plan.invalid {
        plan.bytes
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "C" fn test_provider(
        _: u32,
        face: u8,
        _: Str,
        amount: i64,
        insert: bool,
        sink: Sink,
    ) -> bool {
        if face != 1 || !insert || amount > 10 {
            return false;
        }
        // SAFETY: the borrowed sink must be used synchronously. A malformed
        // provider response for amount 9 deliberately emits twice.
        unsafe {
            (sink.put)(sink.ctx, 0, "updated".into());
            if amount == 9 {
                (sink.put)(sink.ctx, 0, "duplicate".into());
            }
        }
        true
    }

    #[test]
    fn exact_planner_requires_a_single_proposal_for_the_requested_side_and_amount() {
        let provider = Provider {
            size: size_of::<Provider>(),
            plan: test_provider,
        };
        assert_eq!(
            plan_replacement(&provider, 0, 1, "before".into(), 10, true),
            Some(b"updated".to_vec())
        );
        for (face, amount, insert) in [(1, 9, true), (1, 11, true), (2, 10, true), (1, 10, false)] {
            assert!(
                plan_replacement(&provider, 0, face, "before".into(), amount, insert).is_none()
            );
        }
    }
}
