use std::panic::{AssertUnwindSafe, catch_unwind};

use moddedmc_api::{
    Pos, RegistrationError, Registry, abi,
    services::{self, farmersdelight_cookware as cookware},
};

pub(super) fn publish(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    static TABLE: cookware::PortionsTable = cookware::PortionsTable {
        base: cookware::Table {
            size: size_of::<cookware::PortionsTable>(),
            insert,
            extract,
        },
        replace_portion,
    };
    let services = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: the provider publishes an immutable process-lifetime C table.
    unsafe {
        services.publish(
            registry,
            cookware::NAME,
            cookware::VERSION,
            (&raw const TABLE).cast(),
        )
    }
}

unsafe extern "C" fn insert(raw: abi::WorldRef, pos: Pos, bytes: abi::Str, simulate: bool) -> u32 {
    if !(1..=abi::MAX_STACK_BYTES).contains(&bytes.len) {
        return 0;
    }
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: provider borrows a live world and saved stack for this call only.
        unsafe {
            services::with_borrowed_world(raw, |world| {
                let state = super::crops::at(world, pos)?;
                let name = super::CONTENT.get()?.describe_state(state)?;
                let bytes = bytes.bytes();
                match name.split('[').next()? {
                    super::pot::ID => super::pot::offer_containers(world, pos, bytes, simulate),
                    super::stove::ID => {
                        super::stove::offer_food(world, pos, state, bytes, simulate)
                    }
                    super::skillet::ID => {
                        super::skillet::offer_food(world, pos, state, bytes, simulate)
                    }
                    _ => None,
                }
            })
        }
        .flatten()
        .unwrap_or(0)
    }))
    .unwrap_or(0)
}

unsafe extern "C" fn extract(
    raw: abi::WorldRef,
    pos: Pos,
    count: u32,
    expected: abi::Str,
    sink: abi::Sink,
) -> bool {
    if count == 0 || expected.len > abi::MAX_STACK_BYTES {
        return false;
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: provider borrows a live world and expected stack for this call only.
        unsafe {
            services::with_borrowed_world(raw, |world| {
                let expected = (expected.len != 0).then(|| expected.bytes());
                super::pot::take_servings(world, pos, count, expected).or_else(|| {
                    let expected = match expected {
                        Some(bytes) => Some(super::pot::Stack::read(bytes)?),
                        None => None,
                    };
                    portion(world, pos, None, expected.as_ref(), expected.is_none())
                })
            })
        }
        .flatten()
    }));
    let Ok(Some(stack)) = result else {
        return false;
    };
    // SAFETY: Create copies the borrowed saved stack while the sink is live.
    unsafe { (sink.put)(sink.ctx, 0, abi::Str::new(&stack)) };
    true
}

pub(super) struct Portion {
    pub state: u32,
    pub item: &'static str,
    pub sound: &'static str,
}

fn portion(
    world: moddedmc_api::content::World<'_>,
    pos: Pos,
    offered: Option<&str>,
    expected: Option<&super::pot::Stack>,
    simulate: bool,
) -> Option<Vec<u8>> {
    let state = super::crops::at(world, pos)?;
    let plan = super::pies::arm_portion(state, offered)
        .or_else(|| super::feasts::arm_portion(state, offered))?;
    let result = super::pot::Stack::plain(plan.item);
    if expected.is_some_and(|stack| !result.same_item(stack)) {
        return None;
    }
    if offered.is_some()
        && super::pies::can_survive(world, pos, plan.state)
            .or_else(|| super::feasts::can_survive(world, pos, plan.state))
            != Some(true)
    {
        return None;
    }
    let bytes = result.bytes()?;
    if !simulate {
        if !world.compare_state(pos, state, plan.state) {
            return None;
        }
        world.update_comparator_output(pos);
        if let Ok(effects) = moddedmc_api::effects::require() {
            effects.play_sound(
                world,
                [pos.x, pos.y, pos.z].map(|value| f64::from(value) + 0.5),
                plan.sound,
                moddedmc_api::effects::SOUND_BLOCKS,
                1.0,
                1.0,
            );
        }
    }
    Some(bytes)
}

unsafe extern "C" fn replace_portion(
    raw: abi::WorldRef,
    pos: Pos,
    offered: abi::Str,
    simulate: bool,
    sink: abi::Sink,
) -> bool {
    if !(1..=abi::MAX_STACK_BYTES).contains(&offered.len) {
        return false;
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: caller borrows the world and stack for this synchronous call.
        unsafe {
            services::with_borrowed_world(raw, |world| {
                let item = super::pot::Stack::read(offered.bytes())?;
                if item.count != 1 {
                    return None;
                }
                portion(world, pos, Some(&item.id), None, simulate)
            })
        }
        .flatten()
    }));
    let Ok(Some(stack)) = result else {
        return false;
    };
    // SAFETY: caller copies this saved stack synchronously.
    unsafe { (sink.put)(sink.ctx, 0, abi::Str::new(&stack)) };
    true
}
